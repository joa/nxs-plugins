//! One band, both channels, at twice the host rate.
//!
//! ```text
//!  band ─┬─ emphasis ─ type (fading between two on a change) ─┐
//!        │                                                     ├─ − ─ DC block ─ + ─┐
//!        └─ delay ──────────────────────────── dry ────────────┴────────────────────┤
//!                                                                                   │
//!        dry + engaged × (level × shaped − dry) ◄───────────────────────────────────┘
//!          │
//!          └─ Tone ─ Gain ─ out                 (dry also goes to Mix and to the
//!                                                level match, with the unmatched band)
//! ```
//!
//! - **Residual DC block.** Only what the type added (shaped − dry) is high-passed, so
//!   the band's own low end keeps its phase and nothing of it is lost. Asymmetric
//!   curves leave a DC that rises and falls with the signal's envelope; a first-order
//!   blocker at 10 Hz let that through as a thump below 20 Hz, 17 dB over what the
//!   bursts themselves carry there. A 2nd-order Butterworth at 20 Hz takes it out
//!   with 12 dB/octave below. Not steeper: driven hard, the residual is most of the
//!   band (minus what the curve compressed away), and a 4th-order filter's phase
//!   shift kept it from cancelling the dry part cleanly, which raised the crest
//!   factor the shaping had just lowered.
//! - **Level.** Each type's static compensation ([`Settings`]) brings a sine at the
//!   reference level back to its own RMS. What is left, the band hands to the level
//!   match on the summed bands ([`crate::level`]) and takes back its one gain.
//! - **Engaged.** Drive below 6 dB fades the shaped band in (0 dB: fully dry), so a
//!   drive of 0 is exactly the crossover's own output and the first dB are continuous.
//! - **Tone** is after the shaper (docs/cat-a-pult.md, "Tone"): turned down it is a
//!   one-pole low-pass at the band's corner, mixed in, which tames fizz in what the
//!   type added; turned up it is a high shelf of up to +9 dB. At 0 it is exactly flat.

use nxs_dsp::crossover::butterworth;
use nxs_dsp::svf::{Svf, SvfCoefficients};

use crate::types::{Curves, Kind, STAGE_DELAY, Settings, Stage};

/// Smoothing of drive, gain and tone, seconds.
const SMOOTHING: f64 = 0.02;
/// Crossfade between two types, seconds.
const TYPE_FADE: f64 = 0.03;
/// Drive at which the shaped band is fully in, dB.
const ENGAGE_DB: f32 = 6.0;
const DC_HZ: f32 = 20.0;
/// Top of Tone's high shelf, dB.
const TONE_BOOST_DB: f32 = 9.0;

/// A one-pole coefficient for a time constant at a rate.
fn pole(seconds: f64, rate: f64) -> f64 {
    1.0 - (-1.0 / (seconds * rate)).exp()
}

/// Everything a band needs to know from its params, per block.
#[derive(Clone, Copy, Debug)]
pub struct BandParams {
    pub kind: Kind,
    pub drive_db: f32,
    pub gain: f32,
    /// −1..1.
    pub tone: f32,
    /// Tone's corner, Hz.
    pub corner_hz: f32,
}

/// The level match's gain across one chunk of the stream: from `start`, `step` more
/// every high-rate sample. A call may process only a piece of the chunk (the host's
/// blocks don't line up with it); `offset` is where in the chunk the piece starts,
/// so the ramp is the same whatever the block size.
#[derive(Clone, Copy, Debug)]
pub struct LevelRamp {
    pub start: f64,
    pub step: f64,
    pub offset: usize,
}

/// Where a band writes one chunk: its output, its dry band, and its band before the
/// level match, Tone and Gain (what the level match weighs).
pub struct BandIo<'a> {
    pub out: [&'a mut [f32]; 2],
    pub dry: [&'a mut [f32]; 2],
    pub unmatched: [&'a mut [f32]; 2],
}

#[derive(Clone, Copy, Debug, Default)]
struct Smooth(Settings);

impl Smooth {
    #[inline]
    fn toward(&mut self, t: &Settings, k: f64) -> Settings {
        let s = &mut self.0;
        s.pre_gain += k * (t.pre_gain - s.pre_gain);
        s.compensation += k * (t.compensation - s.compensation);
        s.amount += k * (t.amount - s.amount);
        s.ratio += k * (t.ratio - s.ratio);
        s.step += k * (t.step - s.step);
        s.hold += k * (t.hold - s.hold);
        *s
    }
}

#[derive(Clone, Debug)]
struct Channel {
    stage: Stage,
    delay: [f32; STAGE_DELAY],
    dc: Svf,
    tone: f32,
}

pub struct Band {
    rate: f64,
    channels: [Channel; 2],
    delay_pos: usize,
    kind: Kind,
    /// The type being faded out, and how far the fade is (1 = done).
    leaving: Option<Kind>,
    fade: f64,
    now: Smooth,
    then: Smooth,
    then_target: Settings,
    engaged: f64,
    gain: f64,
    tone: f64,
    k_smooth: f64,
    k_fade: f64,
    dc_c: SvfCoefficients,
    /// The type's settings for the current (type, drive), and Tone's coefficient for
    /// the current corner, cached.
    target_for: (Kind, f32),
    target: Settings,
    tone_for: f32,
    tone_k: f32,
    boost: f32,
    /// Every glide has arrived (checked once per chunk).
    settled: bool,
    /// The 4× path is running.
    quad: bool,
}

impl Band {
    pub fn new(rate: f64, p: &BandParams, curves: &Curves) -> Self {
        let channel = Channel {
            stage: Stage::new(rate, &curves.inner),
            delay: [0.0; STAGE_DELAY],
            dc: Svf::default(),
            tone: 0.0,
        };
        let settings = Settings::of(p.kind, p.drive_db, curves);
        Self {
            rate,
            channels: [channel.clone(), channel],
            delay_pos: 0,
            kind: p.kind,
            leaving: None,
            fade: 1.0,
            now: Smooth(settings),
            then: Smooth(settings),
            then_target: settings,
            engaged: (p.drive_db / ENGAGE_DB).clamp(0.0, 1.0) as f64,
            gain: p.gain as f64,
            tone: p.tone as f64,
            k_smooth: pole(SMOOTHING, rate),
            k_fade: 1.0 / (TYPE_FADE * rate),
            dc_c: butterworth(DC_HZ, rate as f32),
            target_for: (p.kind, p.drive_db),
            target: settings,
            tone_for: -1.0,
            tone_k: 0.0,
            boost: 10f32.powf(TONE_BOOST_DB / 20.0) - 1.0,
            settled: false,
            quad: false,
        }
    }

    /// As `new` would build it for `p`: silent, and every glide where `p` puts it.
    pub fn reset(&mut self, p: &BandParams, curves: &Curves) {
        for c in &mut self.channels {
            c.stage.reset();
            c.delay = [0.0; STAGE_DELAY];
            c.dc.reset();
            c.tone = 0.0;
        }
        self.delay_pos = 0;
        let settings = Settings::of(p.kind, p.drive_db, curves);
        self.kind = p.kind;
        self.leaving = None;
        self.fade = 1.0;
        self.now = Smooth(settings);
        self.then = Smooth(settings);
        self.then_target = settings;
        self.engaged = (p.drive_db / ENGAGE_DB).clamp(0.0, 1.0) as f64;
        self.gain = p.gain as f64;
        self.tone = p.tone as f64;
        self.target_for = (p.kind, p.drive_db);
        self.target = settings;
        self.tone_for = -1.0;
        self.tone_k = 0.0;
        self.settled = false;
        self.quad = false;
    }

    /// Processes a piece of a chunk of both channels: `io.out` holds the band on the
    /// way in.
    pub fn process(&mut self, p: &BandParams, curves: &Curves, io: BandIo<'_>, level: LevelRamp) {
        if p.kind != self.kind {
            // Fade from what is playing now (the old type at its current settings).
            self.then = self.now;
            self.then_target = Settings::of(self.kind, p.drive_db, curves);
            self.leaving = Some(self.kind);
            self.kind = p.kind;
            self.fade = 0.0;
            let target = Settings::of(p.kind, p.drive_db, curves);
            self.now = Smooth(target);
            for c in &mut self.channels {
                let e = c.stage.last();
                c.stage.wake(p.kind, curves, e, &target);
            }
        }
        // Worked out again only when a param moved: at a block size of 1 these would
        // otherwise cost more than the sound.
        if (self.kind, p.drive_db) != self.target_for {
            self.target_for = (self.kind, p.drive_db);
            self.target = Settings::of(self.kind, p.drive_db, curves);
        }
        if p.corner_hz != self.tone_for {
            self.tone_for = p.corner_hz;
            self.tone_k =
                (1.0 - (-2.0 * std::f64::consts::PI * p.corner_hz as f64 / self.rate).exp()) as f32;
        }
        let (target, tone_k, boost) = (self.target, self.tone_k, self.boost);
        let engaged_target = (p.drive_db / ENGAGE_DB).clamp(0.0, 1.0) as f64;
        // Once every glide is within a millionth of where it is going, snap and stop
        // gliding until a param moves again. Checked at the start of each chunk of the
        // stream, so the snap lands on the same sample at any block size; a param that
        // moved mid-chunk glides from there on.
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * (1.0 + b.abs());
        let n = &self.now.0;
        let arrived = close(n.pre_gain, target.pre_gain)
            && close(n.compensation, target.compensation)
            && close(n.amount, target.amount)
            && close(n.ratio, target.ratio)
            && close(n.step, target.step)
            && close(n.hold, target.hold)
            && close(self.engaged, engaged_target)
            && close(self.gain, p.gain as f64)
            && close(self.tone, p.tone as f64);
        if level.offset == 0 {
            self.settled = arrived;
        } else {
            self.settled &= arrived;
        }
        if self.settled {
            self.now = Smooth(target);
            self.engaged = engaged_target;
            self.gain = p.gain as f64;
            self.tone = p.tone as f64;
        }
        // The 4× path runs while either type in play needs it. It may stop only at a
        // chunk's start (a fade ending mid-chunk keeps it to the end), so when it
        // stops doesn't depend on the block size; it starts at once when needed.
        let needed = curves.quad(self.kind) || self.leaving.is_some_and(|k| curves.quad(k));
        self.quad = needed || (level.offset > 0 && self.quad);
        let quad = self.quad;

        let BandIo {
            out,
            dry,
            unmatched,
        } = io;
        let [out_l, out_r] = out;
        let [dry_l, dry_r] = dry;
        let [raw_l, raw_r] = unmatched;
        let len = out_l.len();
        for i in 0..len {
            let level = level.start + level.step * (level.offset + i + 1) as f64;
            let s_now = if self.settled {
                target
            } else {
                self.now.toward(&target, self.k_smooth)
            };
            let s_then = if self.leaving.is_some() {
                self.then.toward(&self.then_target, self.k_smooth)
            } else {
                s_now
            };
            if !self.settled {
                self.engaged += self.k_smooth * (engaged_target - self.engaged);
                self.gain += self.k_smooth * (p.gain as f64 - self.gain);
                self.tone += self.k_smooth * (p.tone as f64 - self.tone);
            }
            if self.leaving.is_some() {
                self.fade += self.k_fade;
                if self.fade >= 1.0 {
                    self.fade = 1.0;
                    self.leaving = None;
                }
            }
            let (fade, engaged) = (self.fade, self.engaged);
            let tone = self.tone as f32;
            let gain = self.gain as f32;
            let inputs = [out_l[i], out_r[i]];
            for (ch, c) in self.channels.iter_mut().enumerate() {
                let x = inputs[ch];
                let d = c.delay[self.delay_pos];
                c.delay[self.delay_pos] = x;
                let e = c.stage.feed(curves, x as f64, quad);
                let mut y = c.stage.shape(self.kind, curves, e, &s_now);
                if let Some(old) = self.leaving {
                    let z = c.stage.shape(old, curves, e, &s_then);
                    y = z + fade * (y - z);
                }
                c.stage.advance(e);
                // The residual, high-passed (2nd-order Butterworth at 20 Hz).
                let residual = (y - d as f64) as f32;
                let blocked = c.dc.tick(residual, self.dc_c).hp as f64;
                let shaped = d as f64 + blocked;
                let dry_part = d as f64;
                let raw = dry_part + engaged * (shaped - dry_part);
                let band = (dry_part + engaged * (level * shaped - dry_part)) as f32;
                // Tone: a one-pole low-pass at the corner, mixed in (down) or its
                // complement added as a shelf (up).
                c.tone += tone_k * (band - c.tone);
                let toned = if tone < 0.0 {
                    band + (-tone) * (c.tone - band)
                } else {
                    band + tone * boost * (band - c.tone)
                };
                let (o, dr, r) = if ch == 0 {
                    (&mut out_l[i], &mut dry_l[i], &mut raw_l[i])
                } else {
                    (&mut out_r[i], &mut dry_r[i], &mut raw_r[i])
                };
                *o = toned * gain;
                *dr = d;
                *r = raw as f32;
            }
            self.delay_pos = if self.delay_pos + 1 == STAGE_DELAY {
                0
            } else {
                self.delay_pos + 1
            };
        }
        // Tone's one-pole decays for ever in silence. Stop it at −300 dBFS, before the
        // slow denormal range. Once per piece is enough: a low corner can't fall from
        // there into that range within one, and a high one passes through it in a
        // handful of samples.
        for c in &mut self.channels {
            if c.tone.abs() < 1e-15 {
                c.tone = 0.0;
            }
            c.stage.flush();
        }
    }
}
