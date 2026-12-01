//! The little solar system: gravity, the planets' effects, and the listener.
//!
//! Units: one length unit is the size of the system (planets orbit within about 1.5),
//! time is in seconds. The emitter sits at the origin.
//!
//! ```text
//!                 y (up)
//!                 │   ● planet (orbit r, angle φ, height h)
//!                 │  ╱
//!     ────────────✶────────── x (right)        ✶ emitter, mass = Gravity
//!                ╱
//!               ╱ z (toward the listener)
//!              ◉ camera = listener at (0, 0.9, 2.6), looking at the emitter
//! ```
//!
//! Gravity is Newton's with Plummer softening ε per body, so a particle passing through
//! a body feels a finite pull instead of an infinite one:
//!
//! ```text
//!   a(x) = Σ_j  GM_j · (p_j − x) / (|p_j − x|² + ε_j²)^(3/2)
//!   Φ(x) = Σ_j −GM_j / √(|p_j − x|² + ε_j²)           (for the energy check)
//! ```

use core::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    /// The unit vector, or zero for a (nearly) zero vector.
    pub fn unit(self) -> Self {
        let l = self.length();
        if l > 1e-6 {
            self * (1.0 / l)
        } else {
            Self::default()
        }
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, k: f32) -> Vec3 {
        Vec3::new(self.x * k, self.y * k, self.z * k)
    }
}

pub const PLANETS: usize = 5;

/// What a planet does to the particles near it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Off,
    /// Gain: amount −100 % … +100 % is ×0 … ×2.
    Level,
    /// Pitch: ±100 % is ±24 semitones.
    Tune,
    /// Moves the wave toward sine (−) or square (+).
    Wave,
    /// Pulse width: moves the soft square's edges (±100 % is shift ±0.85).
    Pulse,
    /// Each particle detunes by its own random share of ±50 cents × amount.
    Detune,
    /// Noise on the amplitude: rough, airy.
    Grit,
    /// Like Tune (a red shift, usually down), and it ends particles that cross its
    /// horizon (a sixth of its reach).
    BlackHole,
    /// The voice's filter cutoff: ±100 % is ±4 octaves. The filter belongs to the voice,
    /// so it follows the voice's particles on average, weighted by how loud each is.
    Cutoff,
    /// The voice's filter resonance: ±100 % adds ±1 to Resonance (weighted likewise).
    Resonance,
}

impl Kind {
    pub fn from_index(i: f32) -> Self {
        match i.round() as i32 {
            1 => Kind::Level,
            2 => Kind::Tune,
            3 => Kind::Wave,
            4 => Kind::Pulse,
            5 => Kind::Detune,
            6 => Kind::Grit,
            7 => Kind::BlackHole,
            8 => Kind::Cutoff,
            9 => Kind::Resonance,
            _ => Kind::Off,
        }
    }
}

/// Softening of the emitter and of the planets (length units). With the largest masses
/// and the longest control step (44.1 kHz), ω·dt stays below 0.15, far inside leapfrog's
/// stability limit of 2 (design §2).
pub const EMITTER_SOFTENING: f32 = 0.08;
pub const PLANET_SOFTENING: f32 = 0.06;
/// GM of a planet at Pull 100 %.
pub const PULL_SCALE: f32 = 2.0;
/// A black hole's horizon as a share of its reach.
pub const HORIZON: f32 = 1.0 / 6.0;
/// Particles held at the horizon sit at 1.001 × it; capture reaches to 1.01 ×.
pub const CAPTURE_MARGIN: f32 = 1.01;

/// A planet as the physics sees it, resolved from its params.
#[derive(Clone, Copy, Debug)]
pub struct Planet {
    pub kind: Kind,
    /// Where it is now ([`Sky::at`] moves it along its orbit).
    pub position: Vec3,
    /// Its orbit: radius in the plane, height above it, the angle at song position 0
    /// (radians) and how far it turns per quarter note (radians; 0 stands still).
    pub orbit: f32,
    pub height: f32,
    pub angle: f32,
    pub turn: f32,
    pub gm: f32,
    pub reach: f32,
    /// The proximity curve's k (see [`shape`]).
    pub curve: f32,
    pub far: f32,
    pub near: f32,
}

impl Default for Planet {
    fn default() -> Self {
        Self {
            kind: Kind::Off,
            position: Vec3::default(),
            orbit: 0.0,
            height: 0.0,
            angle: 0.0,
            turn: 0.0,
            gm: 0.0,
            reach: 0.5,
            curve: 1.0,
            far: 0.0,
            near: 0.0,
        }
    }
}

impl Planet {
    /// Where a planet sits: `orbit` from the emitter in the plane, at `angle` radians
    /// (0 = right, π/2 = away from the listener: counter-clockwise seen from above),
    /// `height` above it.
    pub fn place(orbit: f32, angle: f32, height: f32) -> Vec3 {
        Vec3::new(orbit * angle.cos(), height, -orbit * angle.sin())
    }

    /// How far a planet at `orbit` turns per quarter note when one turn at orbit 1
    /// takes `quarters` (None: planets stand still). Kepler's third law: the period
    /// grows as orbit^1.5, so inner planets overtake outer ones, as in a real system.
    /// Below orbit 0.1 the period stops shrinking (a planet on the emitter just spins).
    pub fn turn_per_quarter(orbit: f32, quarters: Option<f32>) -> f32 {
        match quarters {
            Some(q) if q > 0.0 => {
                let r = orbit.max(0.1);
                core::f32::consts::TAU / (q * r * r.sqrt())
            }
            _ => 0.0,
        }
    }

    /// k for a Curve param in −1..=1: 1 is linear, smaller bends the curve up early.
    pub fn curve_k(curve: f32) -> f32 {
        // 4^(−curve): −1 → 4 (late), 0 → 1, 1 → 0.25 (early).
        crate::fast::exp2(-2.0 * curve.clamp(-1.0, 1.0))
    }
}

/// Proximity 0..1 (1 at the planet's centre, 0 at its reach) bent by the curve
/// p / (p + k·(1 − p)): no powers, never NaN, 0 → 0 and 1 → 1 for any k > 0.
#[inline]
pub fn shape(proximity: f32, k: f32) -> f32 {
    let p = proximity.clamp(0.0, 1.0);
    p / (p + k * (1.0 - p)).max(1e-12)
}

/// Every planet's pull on a particle, and the distance to each.
#[derive(Clone, Copy, Debug)]
pub struct Sky {
    pub emitter_gm: f32,
    pub planets: [Planet; PLANETS],
}

/// What the planets do to a particle where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub level: f32,
    pub tune: f32,
    pub wave: f32,
    pub shift: f32,
    pub detune: f32,
    pub grit: f32,
    /// Octaves on the voice's cutoff, and resonance added (both before averaging over
    /// the voice's particles).
    pub cutoff: f32,
    pub resonance: f32,
    /// Inside a black hole's horizon.
    pub captured: bool,
    /// How close the particle is to each planet, after its curve (0 outside its reach):
    /// what makes a planet glow.
    pub near: [f32; PLANETS],
}

impl Sky {
    pub fn new() -> Self {
        Self {
            emitter_gm: 0.0,
            planets: [Planet::default(); PLANETS],
        }
    }

    /// The sky at song time `quarters`: every planet moved along its orbit. The angle
    /// is wrapped in f64 first, so a planet is just as precise in bar 900 as in bar 1.
    pub fn at(&self, quarters: f64) -> Sky {
        let mut sky = *self;
        for p in sky.planets.iter_mut() {
            let turned = (p.turn as f64 * quarters).rem_euclid(core::f64::consts::TAU) as f32;
            p.position = Planet::place(p.orbit, p.angle + turned, p.height);
        }
        sky
    }

    /// Acceleration at `x`, and the distance to each planet (∞ for an empty one).
    #[inline]
    pub fn accel(&self, x: Vec3) -> (Vec3, [f32; PLANETS]) {
        let mut a = pull(x, Vec3::default(), self.emitter_gm, EMITTER_SOFTENING);
        let mut distance = [f32::INFINITY; PLANETS];
        for (p, d) in self.planets.iter().zip(distance.iter_mut()) {
            if p.kind == Kind::Off {
                continue;
            }
            let r = p.position - x;
            *d = r.length();
            if p.gm != 0.0 {
                a = a + pull(x, p.position, p.gm, PLANET_SOFTENING);
            }
        }
        (a, distance)
    }

    /// Potential energy per unit mass at `x`.
    pub fn potential(&self, x: Vec3) -> f32 {
        let well = |at: Vec3, gm: f32, eps: f32| {
            let r = at - x;
            -gm / (r.dot(r) + eps * eps).sqrt()
        };
        let mut phi = well(Vec3::default(), self.emitter_gm, EMITTER_SOFTENING);
        for p in self.planets.iter().filter(|p| p.kind != Kind::Off) {
            phi += well(p.position, p.gm, PLANET_SOFTENING);
        }
        phi
    }

    /// The planets' effects for the distances [`Sky::accel`] returned.
    #[inline]
    pub fn effects(&self, distance: &[f32; PLANETS]) -> Mods {
        let mut m = Mods {
            level: 1.0,
            ..Mods::default()
        };
        for (j, (p, &d)) in self.planets.iter().zip(distance).enumerate() {
            if p.kind == Kind::Off {
                continue;
            }
            let near = shape(1.0 - d / p.reach, p.curve);
            m.near[j] = near;
            let amount = p.far + (p.near - p.far) * near;
            match p.kind {
                Kind::Off => {}
                Kind::Level => m.level *= 1.0 + amount,
                Kind::Tune => m.tune += 24.0 * amount,
                Kind::Wave => m.wave += amount,
                Kind::Pulse => m.shift += 0.85 * amount,
                Kind::Detune => m.detune += amount,
                Kind::Grit => m.grit += amount,
                Kind::Cutoff => m.cutoff += 4.0 * amount,
                Kind::Resonance => m.resonance += amount,
                Kind::BlackHole => {
                    m.tune += 24.0 * amount;
                    // A hair beyond the horizon, so a particle held on it (see
                    // `cloud::hold`) is taken the moment the key is let go.
                    m.captured |= d < p.reach * HORIZON * CAPTURE_MARGIN;
                }
            }
        }
        m
    }
}

impl Default for Sky {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn pull(x: Vec3, at: Vec3, gm: f32, eps: f32) -> Vec3 {
    let r = at - x;
    let s = r.dot(r) + eps * eps;
    r * (gm / (s * s.sqrt()))
}

/// The listener: a camera at [`Listener::EYE`] looking at the emitter. The UI draws
/// the sky through the same camera, so a particle is heard where it is seen.
pub struct Listener;

/// What the listener hears of a particle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    /// −1 (left) … 1 (right): the sine of the particle's azimuth seen from the camera.
    pub pan: f32,
    /// Distance from the camera.
    pub distance: f32,
    /// Speed away from the camera (negative: approaching).
    pub receding: f32,
}

impl Listener {
    pub const EYE: Vec3 = Vec3::new(0.0, 0.9, 2.6);
    /// Half the camera's horizontal view angle, degrees. The whole system (planets out
    /// to orbit 1.5) fits in it.
    pub const HALF_VIEW_DEGREES: f32 = 30.0;
    /// 1 / sin(half view): a particle at the edge of the view pans fully.
    pub const WIDTH: f32 = 2.0;

    /// Distance from the camera to the emitter: particles there play at unit level.
    pub fn reference() -> f32 {
        Self::EYE.length()
    }

    /// The camera's right and forward axes (up is +y in the world).
    pub fn axes() -> (Vec3, Vec3) {
        let forward = (Vec3::default() - Self::EYE).unit();
        let right = forward.cross(Vec3::new(0.0, 1.0, 0.0)).unit();
        (right, forward)
    }

    /// The pan, distance and radial speed of a particle at `x` moving at `v`.
    #[inline]
    pub fn hear(right: Vec3, forward: Vec3, x: Vec3, v: Vec3) -> Heard {
        let rel = x - Self::EYE;
        let cx = rel.dot(right);
        let cz = rel.dot(forward);
        let distance = rel.length();
        // sin(azimuth): continuous everywhere (behind the camera it folds to the front,
        // as stereo must), and centred directly above or below, where it's undefined.
        // Scaled so the edges of the view are the speakers.
        let pan = (Self::WIDTH * cx / (cx * cx + cz * cz + 1e-12).sqrt()).clamp(-1.0, 1.0);
        let receding = rel.dot(v) / distance.max(1e-3);
        Heard {
            pan,
            distance,
            receding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_shape_ends_and_middle() {
        for k in [0.25, 1.0, 4.0] {
            assert_eq!(shape(0.0, k), 0.0);
            assert_eq!(shape(1.0, k), 1.0);
            assert_eq!(shape(-3.0, k), 0.0);
        }
        assert!((shape(0.5, 1.0) - 0.5).abs() < 1e-6);
        assert!(shape(0.5, 0.25) > 0.75);
        assert!(shape(0.5, 4.0) < 0.25);
    }

    #[test]
    fn width_is_one_over_the_sine_of_the_half_view() {
        let w = 1.0 / Listener::HALF_VIEW_DEGREES.to_radians().sin();
        assert!((w - Listener::WIDTH).abs() < 1e-5);
    }

    #[test]
    fn the_listener_pans_right_and_left() {
        let (right, forward) = Listener::axes();
        let h = Listener::hear(right, forward, Vec3::new(1.0, 0.0, 0.0), Vec3::default());
        assert!(h.pan > 0.3);
        let h = Listener::hear(right, forward, Vec3::new(-1.0, 0.0, 0.0), Vec3::default());
        assert!(h.pan < -0.3);
        let h = Listener::hear(right, forward, Vec3::default(), Vec3::new(0.0, 0.0, 1.0));
        assert!(h.pan.abs() < 1e-6 && h.receding < -0.9);
        // At the eye itself: finite.
        let h = Listener::hear(right, forward, Listener::EYE, Vec3::new(1.0, 1.0, 1.0));
        assert!(h.pan.is_finite() && h.receding.is_finite());
    }
}
