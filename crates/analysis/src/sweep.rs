//! Frequency response and harmonic distortion from one exponential sine sweep.
//!
//! An exponential sweep spends equal time per octave. Played through a system, its
//! k-th harmonic is the sweep itself, arriving early: at the moment the sweep is at f,
//! harmonic k sits at k·f, where the sweep will be L·ln k seconds later. Deconvolving
//! the output by the sweep therefore turns every harmonic into its own impulse
//! response, at a negative time (Farina, "Simultaneous measurement of impulse response
//! and distortion with a swept-sine technique", AES 108th Convention, 2000):
//!
//! ```text
//!   deconvolved output
//!     │  h₃     h₂            h₁ (the linear response)
//!     │  ▌      ▌             ▌▖▖▖▖▖▖▖ ...
//!   ──┼──┼──────┼─────────────┼──────────────► time
//!       −L·ln3  −L·ln2        0
//! ```
//!
//! The sweep is Novák's "synchronized" form, x(t) = sin(2π·f₁·L·e^{t/L}) with f₁·L a
//! whole number (Novák, Lotton & Simon, "Synchronized swept-sine: theory, application,
//! and implementation", JAES 63(10), 2015). Then k times the sweep's phase is exactly
//! the phase L·ln k later, so each harmonic response is a clean, undelayed copy of
//! the harmonic's own filter, not one rotated by an arbitrary phase.
//!
//! Deconvolution here is a spectral division by the sweep's own spectrum (with a small
//! regularisation outside the swept band), so the result is exact for a linear system
//! wherever the sweep has energy, ripple and all.
//!
//! Reading the results:
//! - [`Response::gain_db`] is |H₁(f)|.
//! - [`Response::harmonic_db`] is the level of harmonic k relative to the
//!   fundamental when a sine of the sweep's amplitude at f goes in: |Hₖ(k·f)| / |H₁(f)|.
//!   It holds while k·f lies inside the sweep.

use nxs_dsp::fft::fft;
use std::f64::consts::PI;

/// A synchronized exponential sweep from `f1` to `f2`.
#[derive(Clone, Debug)]
pub struct Sweep {
    pub f1: f64,
    pub f2: f64,
    pub rate: f64,
    /// The sweep's time constant: seconds per factor e in frequency.
    pub l: f64,
    /// The sweep at amplitude 1.
    pub signal: Vec<f64>,
}

impl Sweep {
    /// About `seconds` long; the exact length makes f₁·L a whole number.
    pub fn new(f1: f64, f2: f64, seconds: f64, rate: f64) -> Self {
        let l = (f1 * seconds / (f2 / f1).ln()).round().max(1.0) / f1;
        let len = (l * (f2 / f1).ln() * rate).round() as usize;
        let signal = (0..len)
            .map(|i| (2.0 * PI * f1 * l * (i as f64 / rate / l).exp()).sin())
            .collect();
        Self {
            f1,
            f2,
            rate,
            l,
            signal,
        }
    }

    /// The sweep at `amplitude`, followed by `tail` seconds of silence for the
    /// system's response to ring out.
    pub fn render(&self, amplitude: f64, tail: f64) -> Vec<f32> {
        let mut x: Vec<f32> = self.signal.iter().map(|s| (s * amplitude) as f32).collect();
        x.resize(x.len() + (tail * self.rate) as usize, 0.0);
        x
    }

    /// Deconvolves `output` (the system's response to [`Sweep::render`] at
    /// `amplitude`) and cuts out the linear response and `harmonics − 1` harmonic
    /// responses. `ir_seconds` is how long the linear response may ring.
    pub fn analyse(
        &self,
        output: &[f32],
        amplitude: f64,
        harmonics: usize,
        ir_seconds: f64,
    ) -> Response {
        let rate = self.rate;
        let k_max = harmonics.max(1);
        // Room for the output, the harmonics before time 0 and the linear tail after.
        let before = self.l * (k_max as f64).ln() + 0.1;
        let needed = output.len() + ((before + ir_seconds) * rate) as usize;
        let n = needed.next_power_of_two() * 2;

        let mut xr = vec![0.0; n];
        let mut xi = vec![0.0; n];
        for (d, s) in xr.iter_mut().zip(&self.signal) {
            *d = s * amplitude;
        }
        fft(&mut xr, &mut xi);
        let mut yr = vec![0.0; n];
        let mut yi = vec![0.0; n];
        for (d, s) in yr.iter_mut().zip(output) {
            *d = *s as f64;
        }
        fft(&mut yr, &mut yi);

        // H = Y·X̄ / (|X|² + ε). ε is tiny next to the swept band's power, so inside
        // the band this is exact division; outside it, H falls to 0 instead of
        // dividing noise by nothing.
        let peak_power = xr
            .iter()
            .zip(&xi)
            .map(|(r, i)| r * r + i * i)
            .fold(0.0_f64, f64::max);
        let eps = peak_power * 1e-9;
        let mut hr = vec![0.0; n];
        let mut hi = vec![0.0; n];
        for k in 0..n {
            let p = xr[k] * xr[k] + xi[k] * xi[k] + eps;
            hr[k] = (yr[k] * xr[k] + yi[k] * xi[k]) / p;
            hi[k] = (yi[k] * xr[k] - yr[k] * xi[k]) / p;
        }
        // Inverse FFT by conjugation.
        for v in hi.iter_mut() {
            *v = -*v;
        }
        fft(&mut hr, &mut hi);
        let h: Vec<f64> = hr.iter().map(|v| v / n as f64).collect();

        // Cut each response out. Harmonic k starts at −L·ln k and must end before
        // harmonic k−1 starts; a short lead-in catches what rings a little early.
        let at = |t: f64| -> usize { ((t * rate).round() as i64).rem_euclid(n as i64) as usize };
        let mut spectra = Vec::with_capacity(k_max);
        for k in 1..=k_max {
            let start = -self.l * (k as f64).ln();
            let (lead, length) = if k == 1 {
                let lead = if k_max > 1 {
                    0.1 * self.l * 2f64.ln()
                } else {
                    0.05
                };
                (lead, ir_seconds)
            } else {
                let gap = self.l * (k as f64 / (k - 1) as f64).ln();
                (
                    0.1 * gap.min(self.l * ((k + 1) as f64 / k as f64).ln()),
                    0.8 * gap,
                )
            };
            let lead_n = (lead * rate) as usize;
            let len_n = ((lead + length) * rate) as usize;
            let first = at(start - lead);
            let m = len_n.next_power_of_two() * 4;
            let mut re = vec![0.0; m];
            let mut im = vec![0.0; m];
            for i in 0..len_n {
                // Half-Hann fades over the lead-in and the last 10 %, so the cut adds
                // no ripple of its own.
                let fade_out = len_n / 10;
                let w = if i < lead_n {
                    0.5 - 0.5 * (PI * i as f64 / lead_n.max(1) as f64).cos()
                } else if i + fade_out >= len_n {
                    0.5 - 0.5 * (PI * (len_n - i) as f64 / fade_out.max(1) as f64).cos()
                } else {
                    1.0
                };
                re[i] = h[(first + i) % n] * w;
            }
            fft(&mut re, &mut im);
            spectra.push(
                (0..=m / 2)
                    .map(|b| (re[b] * re[b] + im[b] * im[b]).sqrt())
                    .collect(),
            );
        }
        Response {
            rate,
            f1: self.f1,
            f2: self.f2,
            spectra,
        }
    }
}

/// What a sweep measured: magnitude spectra of the linear and harmonic responses.
#[derive(Clone, Debug)]
pub struct Response {
    pub rate: f64,
    pub f1: f64,
    pub f2: f64,
    /// `spectra[k − 1]` is |Hₖ| on a grid from 0 to Nyquist.
    spectra: Vec<Vec<f64>>,
}

impl Response {
    fn magnitude(&self, k: usize, hz: f64) -> f64 {
        let s = &self.spectra[k - 1];
        let bin = hz / (self.rate / 2.0) * (s.len() - 1) as f64;
        let i = (bin.floor() as usize).min(s.len() - 2);
        let t = bin - i as f64;
        s[i] * (1.0 - t) + s[i + 1] * t
    }

    /// |H₁(f)| in dB.
    pub fn gain_db(&self, hz: f64) -> f64 {
        20.0 * self.magnitude(1, hz).max(1e-15).log10()
    }

    /// Harmonic k of a sine at `hz`, in dB relative to its fundamental.
    pub fn harmonic_db(&self, k: usize, hz: f64) -> f64 {
        20.0 * (self.magnitude(k, k as f64 * hz).max(1e-15) / self.magnitude(1, hz).max(1e-15))
            .log10()
    }

    /// The highest point of |H₁| between `from` and `to` Hz: (Hz, dB). Reads every
    /// bin, then refines with a parabola through the top three (in dB).
    pub fn peak_db(&self, from: f64, to: f64) -> (f64, f64) {
        let s = &self.spectra[0];
        let hz_per_bin = self.rate / 2.0 / (s.len() - 1) as f64;
        let (a, b) = (
            (from / hz_per_bin).ceil() as usize,
            ((to / hz_per_bin) as usize).min(s.len() - 2),
        );
        let db = |i: usize| 20.0 * s[i].max(1e-15).log10();
        let top = (a.max(1)..=b)
            .max_by(|&i, &j| s[i].total_cmp(&s[j]))
            .unwrap_or(a);
        let (l, c, r) = (db(top - 1), db(top), db(top + 1));
        let denom = l - 2.0 * c + r;
        let shift = if denom.abs() > 1e-12 {
            0.5 * (l - r) / denom
        } else {
            0.0
        };
        (
            (top as f64 + shift) * hz_per_bin,
            c - 0.25 * (l - r) * shift,
        )
    }

    /// Log-spaced points (Hz, dB) of |H₁| from `from` to `to`, `per_octave` a octave.
    pub fn curve(&self, from: f64, to: f64, per_octave: usize) -> Vec<(f64, f64)> {
        let steps = ((to / from).log2() * per_octave as f64).ceil() as usize;
        (0..=steps)
            .map(|i| {
                let hz = from * 2f64.powf(i as f64 / per_octave as f64);
                (hz, self.gain_db(hz))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nxs_dsp::biquad::{Biquad, Coefficients, Shape};
    use nxs_dsp::svf::{Svf, SvfCoefficients};

    const RATE: f64 = 48_000.0;

    fn sweep() -> Sweep {
        Sweep::new(10.0, 23_000.0, 4.0, RATE)
    }

    /// Log-spaced test frequencies from 30 Hz to 0.9·Nyquist.
    fn band() -> Vec<f64> {
        (0..=60)
            .map(|i| 30.0 * (0.45 * RATE / 30.0).powf(i as f64 / 60.0))
            .collect()
    }

    #[test]
    fn a_pure_delay_is_flat() {
        let s = sweep();
        let x = s.render(0.5, 0.2);
        let mut y = vec![0.0f32; x.len()];
        y[37..].copy_from_slice(&x[..x.len() - 37]);
        let r = s.analyse(&y, 0.5, 1, 0.1);
        for hz in band() {
            let db = r.gain_db(hz);
            assert!(db.abs() < 0.1, "{hz:.0} Hz: {db:.3} dB");
        }
    }

    #[test]
    fn a_matched_bell_reads_its_exact_response() {
        let s = sweep();
        let c = Coefficients::matched(
            Shape::Bell {
                hz: 1000.0,
                q: 4.0,
                db: 12.0,
            },
            RATE,
        );
        let mut f = Biquad::new(c);
        let x = s.render(0.25, 0.5);
        let y: Vec<f32> = x.iter().map(|&v| f.tick(v)).collect();
        let r = s.analyse(&y, 0.25, 1, 0.4);
        for hz in band() {
            let (got, want) = (r.gain_db(hz), c.response_db(hz, RATE));
            assert!(
                (got - want).abs() < 0.1,
                "{hz:.0} Hz: {got:.3} vs {want:.3}"
            );
        }
    }

    #[test]
    fn the_peak_of_a_resonant_low_pass_is_its_q() {
        // A TPT SVF is the bilinear transform of the analog prototype, which keeps the
        // peak's height: Q/√(1 − 1/(4Q²)) for the low-pass output.
        let s = sweep();
        let q = 10.0_f64;
        let c = SvfCoefficients {
            g: (PI * 2000.0 / RATE).tan() as f32,
            k: (1.0 / q) as f32,
        };
        let mut f = Svf::default();
        let x = s.render(0.05, 0.5);
        let y: Vec<f32> = x.iter().map(|&v| f.tick(v, c).lp).collect();
        let r = s.analyse(&y, 0.05, 1, 0.4);
        let want = 20.0 * (q / (1.0 - 1.0 / (4.0 * q * q)).sqrt()).log10();
        let (hz, db) = r.peak_db(100.0, 10_000.0);
        assert!(
            (db - want).abs() < 0.1,
            "peak {db:.3} dB at {hz:.0} Hz, want {want:.3}"
        );
    }

    /// x + c·x² gives H2/H1 = c·A/2; x + c·x³ gives H3/H1 = (c·A³/4)/(A + 3c·A³/4).
    #[test]
    fn harmonics_of_known_polynomials() {
        let s = sweep();
        for dbfs in [-30.0, -12.0, 0.0] {
            let a: f64 = 10f64.powf(dbfs / 20.0);
            for (order, c) in [(2usize, 0.01), (2, 0.3), (3, 0.01), (3, 0.3)] {
                let x = s.render(a, 0.1);
                let y: Vec<f32> = x
                    .iter()
                    .map(|&v| {
                        let v = v as f64;
                        (v + c * v.powi(order as i32)) as f32
                    })
                    .collect();
                let r = s.analyse(&y, a, 3, 0.05);
                let want = if order == 2 {
                    20.0 * (c * a / 2.0).log10()
                } else {
                    20.0 * ((c * a.powi(3) / 4.0) / (a + 0.75 * c * a.powi(3))).log10()
                };
                if want < -80.0 {
                    continue;
                }
                for hz in [100.0, 1000.0, 5000.0] {
                    let got = r.harmonic_db(order, hz);
                    assert!(
                        (got - want).abs() < 0.5,
                        "x + {c}·x^{order} at {dbfs} dBFS, {hz} Hz: H{order} {got:.2} dB, want {want:.2}"
                    );
                }
            }
        }
    }
}
