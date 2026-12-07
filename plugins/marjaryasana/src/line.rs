//! A whole-sample delay whose time changes by crossfading two taps.
//!
//! Moving one read point would skip or repeat samples (a click), and gliding it would
//! bend the pitch. Instead a second tap starts at the new delay and the output fades
//! from the old tap to it:
//!
//! ```text
//!  gain │ old ‾‾‾‾╲             ╱‾‾‾‾ new
//!       │          ╲  20 ms   ╱
//!       │           ╲_______╱
//!       └──────────────────────────── time
//! ```
//!
//! Outside a fade the output is the stored sample itself, so the line is bit-exact.

use nxs_dsp::delay::DelayLine;

pub struct FadingDelay {
    line: DelayLine,
    /// The tap playing now (or fading out).
    current: usize,
    /// The tap fading in, while a fade runs.
    next: Option<usize>,
    /// The latest delay asked for during a fade; it starts when the fade ends.
    queued: Option<usize>,
    /// Samples into the fade, and its length.
    at: usize,
    len: usize,
    max: usize,
}

impl FadingDelay {
    /// Room for delays up to `max` samples, fades of `fade` samples, starting at
    /// `delay` with no fade. Allocates: call from `Plugin::new`.
    pub fn new(max: usize, fade: usize, delay: usize) -> Self {
        Self {
            line: DelayLine::new(max + 1),
            current: delay.min(max),
            next: None,
            queued: None,
            at: 0,
            len: fade.max(1),
            max,
        }
    }

    /// The delay once every fade has run, samples.
    pub fn target(&self) -> usize {
        self.queued.or(self.next).unwrap_or(self.current)
    }

    /// Whether a fade is running.
    pub fn fading(&self) -> bool {
        self.next.is_some()
    }

    /// Asks for `delay` samples. Starts a fade now, or after the one running.
    pub fn set(&mut self, delay: usize) {
        let delay = delay.min(self.max);
        match self.next {
            None if delay != self.current => {
                self.next = Some(delay);
                self.at = 0;
            }
            None => {}
            // During a fade: wait for it. Asking for where it is headed cancels a wait.
            Some(next) => self.queued = (delay != next).then_some(delay),
        }
    }

    /// Takes one input sample and returns the output.
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        self.line.push(x);
        let Some(next) = self.next else {
            return self.line.at(self.current);
        };
        let old = self.line.at(self.current);
        let new = self.line.at(next);
        self.at += 1;
        let y = old + (self.at as f32 / (self.len + 1) as f32) * (new - old);
        if self.at == self.len {
            self.current = next;
            self.next = None;
            if let Some(queued) = self.queued.take() {
                self.set(queued);
            }
        }
        y
    }

    /// Empty, at the delay last asked for, no fade: as `new` builds it.
    pub fn reset(&mut self) {
        self.line.reset();
        self.current = self.target();
        self.next = None;
        self.queued = None;
        self.at = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(n: usize) -> Vec<f32> {
        (0..n).map(|i| i as f32 + 1.0).collect()
    }

    #[test]
    fn at_rest_it_is_the_input_shifted() {
        for delay in [0, 1, 7, 1000] {
            let mut d = FadingDelay::new(2000, 10, delay);
            let x = ramp(3000);
            let y: Vec<f32> = x.iter().map(|&v| d.tick(v)).collect();
            for n in 0..x.len() {
                let expected = if n >= delay { x[n - delay] } else { 0.0 };
                assert_eq!(
                    y[n].to_bits(),
                    expected.to_bits(),
                    "delay {delay}, sample {n}"
                );
            }
        }
    }

    #[test]
    fn a_change_fades_over_its_length_and_then_is_exact() {
        let mut d = FadingDelay::new(2000, 100, 10);
        let x = ramp(2000);
        let mut y = Vec::new();
        for (n, &v) in x.iter().enumerate() {
            if n == 500 {
                d.set(30);
            }
            y.push(d.tick(v));
        }
        // During the fade the output lies between the two taps.
        for n in 500..600 {
            let (a, b) = (x[n - 10], x[n - 30]);
            assert!(y[n] <= a.max(b) && y[n] >= a.min(b), "{n}");
        }
        for n in 600..2000 {
            assert_eq!(y[n], x[n - 30], "{n}");
        }
    }

    #[test]
    fn a_change_during_a_fade_waits_and_the_latest_wins() {
        let mut d = FadingDelay::new(2000, 100, 10);
        let x = ramp(2000);
        let mut y = Vec::new();
        for (n, &v) in x.iter().enumerate() {
            match n {
                500 => d.set(30),
                520 => d.set(50),
                540 => d.set(70),
                _ => {}
            }
            y.push(d.tick(v));
        }
        assert_eq!(d.target(), 70);
        // The second fade (30 → 70) starts when the first ends, at 600, and ends at 700.
        for n in 700..2000 {
            assert_eq!(y[n], x[n - 70], "{n}");
        }
        // 50 was never a tap: between 600 and 700 the output lies between 30 and 70.
        for n in 600..700 {
            let (a, b) = (x[n - 30], x[n - 70]);
            assert!(y[n] <= a.max(b) && y[n] >= a.min(b), "{n}");
        }
    }

    #[test]
    fn reset_empties_the_line_and_lands_on_the_target() {
        let mut d = FadingDelay::new(100, 10, 5);
        for v in ramp(50) {
            d.tick(v);
        }
        d.set(20);
        d.tick(1.0);
        d.reset();
        assert!(!d.fading());
        assert_eq!(d.target(), 20);
        for _ in 0..30 {
            assert_eq!(d.tick(0.0), 0.0);
        }
    }
}
