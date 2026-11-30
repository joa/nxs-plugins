//! Measures WAV files with the validated analysers and prints one JSON object per file.
//!
//!   cargo run --release -p nxs-analysis --example meter -- a.wav b.wav
//!   cargo run --release -p nxs-analysis --example meter -- --aliasing 9000 tone.wav
//!
//! Loudness (LUFS, LU) and peaks (dBTP, dBFS) come from `nxs_analysis::loudness`,
//! aliasing (dB) from `nxs_analysis::aliasing` on the left channel's steady middle.

use nxs_analysis::{aliasing, loudness, read_wav_stereo};

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let mut f0 = None;
    if args.peek().map(String::as_str) == Some("--aliasing") {
        args.next();
        f0 = Some(
            args.next()
                .expect("--aliasing <f0>")
                .parse::<f64>()
                .expect("f0 in Hz"),
        );
    }
    for path in args {
        let (left, right, rate) = read_wav_stereo(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let r = loudness(&left, &right, rate as f32);
        let mut line = format!(
            "{{\"file\":{:?},\"integrated\":{:.3},\"max_momentary\":{:.3},\"max_short_term\":{:.3},\"range\":{:.3},\"true_peak\":{:.3},\"sample_peak\":{:.3}",
            path,
            r.integrated,
            r.max_momentary,
            r.max_short_term,
            r.range,
            r.true_peak,
            r.sample_peak
        );
        if let Some(f0) = f0 {
            let n = left.len();
            let a = aliasing(&left[n / 4..3 * n / 4], rate as f64, f0);
            line += &format!(
                ",\"aliasing\":{{\"f0\":{:.3},\"total_db\":{:.2},\"worst_db\":{:.2},\"folded_db\":{:.2},\"folded_worst_db\":{:.2}}}",
                a.f0, a.total_db, a.worst_db, a.folded_db, a.folded_worst_db
            );
        }
        println!("{}}}", line.replace("-inf", "-999").replace("inf", "999"));
    }
}
