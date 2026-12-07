//! The latency of every plugin in this repo that has one, in one place.
//!
//! NXS gives a plugin no way to report its latency, so Audiotool can't compensate
//! it (docs/marjaryasana.md; not yet measured in Studio). Marjaryasana delays the other tracks by hand, and its
//! Match settings must equal what each plugin really does at the current sample rate.
//! So the numbers live here, and both sides read them: Floof sizes its FFT with
//! [`floof::fft_size`], Final Cat Pro's warmth stage pads to [`final_cat_pro::WARMTH`],
//! Cat-a-pult builds its 4× stage from [`cat_a_pult::INNER_TAPS`], and Marjaryasana
//! adds up the same functions. Each plugin's own tests measure that its output really
//! is this late.
//!
//! Plugins with no latency (Nine Lives, Whiskers, Schrödinger, every instrument but
//! Nyan Vocalist's few samples) aren't listed: they need no compensation.

/// Floof: an STFT of N samples with hop R = N/4 delays by N + R.
pub mod floof {
    /// FFT size for a sample rate: 2048 up to 48 kHz, scaled with the rate above, so
    /// a hop stays about 10.7 ms (docs/floof/design.md §2).
    pub fn fft_size(sample_rate: f32) -> usize {
        if sample_rate <= 50_000.0 {
            2048
        } else if sample_rate <= 100_000.0 {
            4096
        } else {
            8192
        }
    }

    /// The latency, samples: N + R (docs/floof/design.md §10). The same for every
    /// setting: the dry path is delayed to match.
    pub fn latency(sample_rate: f32) -> usize {
        let n = fft_size(sample_rate);
        n + n / 4
    }
}

/// Final Cat Pro: the warmth stage, then the lookahead limiter.
pub mod final_cat_pro {
    use crate::limiter::Limiter;

    /// The warmth stage's delay in whole samples. Its oversampled path is 39.75
    /// samples late (halfbands 38.5, FIR 1, ADAA 0.25); off (Warmth 0) it is a plain
    /// delay of exactly this, and the rest of the plugin aligns to it.
    pub const WARMTH: usize = 40;

    /// The plugin's total latency, samples, for every setting: [`WARMTH`] plus the
    /// limiter's lookahead. With Warmth up, the processed sound is a quarter sample
    /// earlier than this (see `WARMTH`).
    pub fn latency(sample_rate: f32) -> usize {
        WARMTH + Limiter::latency_at(sample_rate)
    }
}

/// Cat-a-pult: one 2× round trip through the halfbands, and a distortion stage at 2×.
pub mod cat_a_pult {
    use crate::halfband;
    use crate::shaper::EMPHASIS_DELAY;

    /// The inner halfband (2× → 4×): 27 taps, 98.6 dB.
    pub const INNER_TAPS: usize = 27;
    /// Delay of a stage at 2×, samples there: the 4× path's (the inner pair,
    /// (27 − 2)/2 = 12.5, plus emphasis and ADAA at 4×, 5 samples there, 2.5 here).
    /// The 2× types are padded to it.
    pub const STAGE_DELAY: usize = (INNER_TAPS - 2 + EMPHASIS_DELAY) / 2;
    const _: () = assert!((INNER_TAPS - 2 + EMPHASIS_DELAY).is_multiple_of(2));

    /// Total latency in host samples: the halfband round trip (77 samples at 2×) and
    /// a stage, halved. The same at every rate and setting.
    pub const LATENCY: usize = (halfband::ROUND_TRIP_DELAY + STAGE_DELAY) / 2;
    const _: () = assert!(
        (halfband::ROUND_TRIP_DELAY + STAGE_DELAY).is_multiple_of(2),
        "the latency must be whole host samples"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_in_the_docs() {
        // docs/marjaryasana.md lists these; a change here must change the docs.
        let rates = [44_100.0, 48_000.0, 96_000.0, 192_000.0];
        let floof: Vec<_> = rates.iter().map(|&r| floof::latency(r)).collect();
        let fcp: Vec<_> = rates.iter().map(|&r| final_cat_pro::latency(r)).collect();
        assert_eq!(floof, [2560, 2560, 5120, 10240]);
        assert_eq!(fcp, [145, 151, 223, 367]);
        assert_eq!(cat_a_pult::LATENCY, 46);
    }

    #[test]
    fn the_limiter_built_is_as_late_as_its_formula() {
        for rate in [22_050.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 192_000.0] {
            let built = crate::limiter::Limiter::new(rate).latency();
            assert_eq!(
                built,
                crate::limiter::Limiter::latency_at(rate),
                "{rate} Hz"
            );
        }
    }
}
