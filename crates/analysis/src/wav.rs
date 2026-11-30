//! WAV files: 32-bit float out, 16/24/32-bit PCM or 32-bit float in (first channel).

use std::fs;
use std::io;
use std::path::Path;

/// Writes mono 32-bit float samples.
pub fn write_wav(path: impl AsRef<Path>, samples: &[f32], sample_rate: u32) -> io::Result<()> {
    let data_len = (samples.len() * 4) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&3_u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&1_u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    out.extend_from_slice(&4_u16.to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(dir) = path.as_ref().parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, out)
}

/// Writes interleaved stereo 32-bit float samples.
pub fn write_wav_stereo(
    path: impl AsRef<Path>,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
) -> io::Result<()> {
    let frames = left.len().min(right.len());
    let data_len = (frames * 8) as u32;
    let mut out = Vec::with_capacity(44 + frames * 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&3_u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&2_u16.to_le_bytes()); // stereo
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 8).to_le_bytes());
    out.extend_from_slice(&8_u16.to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        out.extend_from_slice(&left[i].to_le_bytes());
        out.extend_from_slice(&right[i].to_le_bytes());
    }
    if let Some(dir) = path.as_ref().parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, out)
}

/// Reads the first channel and the sample rate.
pub fn read_wav(path: impl AsRef<Path>) -> io::Result<(Vec<f32>, u32)> {
    let (channels, rate) = read_wav_channels(path)?;
    Ok((channels.into_iter().next().unwrap_or_default(), rate))
}

/// Reads a stereo file as (left, right, rate). A mono file gives the same channel
/// twice.
pub fn read_wav_stereo(path: impl AsRef<Path>) -> io::Result<(Vec<f32>, Vec<f32>, u32)> {
    let (mut channels, rate) = read_wav_channels(path)?;
    let left = channels.remove(0);
    let right = if channels.is_empty() {
        left.clone()
    } else {
        channels.remove(0)
    };
    Ok((left, right, rate))
}

/// Reads every channel, de-interleaved, and the sample rate.
pub fn read_wav_channels(path: impl AsRef<Path>) -> io::Result<(Vec<Vec<f32>>, u32)> {
    let bytes = fs::read(path)?;
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad("not a RIFF/WAVE file"));
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at =
        |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);

    let (mut format, mut channels, mut rate, mut bits) = (0, 0, 0, 0);
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32_at(pos + 4) as usize;
        let body = pos + 8;
        if id == b"fmt " {
            format = u16_at(body);
            channels = u16_at(body + 2) as usize;
            rate = u32_at(body + 4);
            bits = u16_at(body + 14) as usize;
            if format == 0xFFFE {
                format = u16_at(body + 24); // WAVE_FORMAT_EXTENSIBLE: sub-format GUID
            }
        } else if id == b"data" {
            let end = (body + len).min(bytes.len());
            let frame = channels * bits / 8;
            if frame == 0 {
                return Err(bad("data before fmt"));
            }
            let samples = bytes[body..end]
                .chunks_exact(bits / 8)
                .map(|f| match (format, bits) {
                    (3, 32) => f32::from_le_bytes([f[0], f[1], f[2], f[3]]),
                    (1, 16) => i16::from_le_bytes([f[0], f[1]]) as f32 / 32768.0,
                    (1, 24) => {
                        (i32::from_le_bytes([0, f[0], f[1], f[2]]) >> 8) as f32 / 8_388_608.0
                    }
                    (1, 32) => {
                        i32::from_le_bytes([f[0], f[1], f[2], f[3]]) as f32 / 2_147_483_648.0
                    }
                    _ => f32::NAN,
                })
                .collect::<Vec<_>>();
            if samples.first().is_some_and(|s| s.is_nan()) {
                return Err(bad("unsupported sample format"));
            }
            let channels = (0..channels.max(1))
                .map(|c| {
                    samples
                        .iter()
                        .skip(c)
                        .step_by(channels.max(1))
                        .copied()
                        .collect()
                })
                .collect();
            return Ok((channels, rate));
        }
        pos = body + len + (len & 1);
    }
    Err(bad("no data chunk"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join("nxs-analysis-wav-test");
        let path = dir.join("x.wav");
        let samples = [0.0, 0.5, -0.25, 1.0];
        write_wav(&path, &samples, 48000).unwrap();
        let (back, rate) = read_wav(&path).unwrap();
        assert_eq!(rate, 48000);
        assert_eq!(back, samples);
    }
}
