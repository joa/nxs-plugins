//! Reading what the host writes into memory before each block.
//!
//! The host owns a few fixed address ranges in our memory (the NXS memory map):
//!
//! | Address                  | Contents                                   |
//! |--------------------------|--------------------------------------------|
//! | 65536 + 4·id (id < 64)   | f32 plain value of param `id`              |
//! | 69632 + 4·(id − 64)      | f32 plain value of params 64..1023         |
//! | 66048                    | f64 tempo in BPM                           |
//! | 66056                    | f64 song position in quarter notes         |
//! | 66072                    | f64 samples per quarter note               |
//! | 66104                    | i32 playing flag (non-zero = playing)      |
//! | 98304 / 114688           | f32 sidechain left / right, 4096 frames    |
//! | 131072                   | i32 sidechain-connected flag               |
//!
//! We only ever read these. Writing to them faults the device.

const PARAMS_LOW: usize = 65536;
const PARAMS_HIGH: usize = 69632;
const TEMPO: usize = 66048;
const POSITION: usize = 66056;
const SAMPLES_PER_QUARTER: usize = 66072;
const PLAYING: usize = 66104;
const SIDECHAIN_LEFT: usize = 98304;
const SIDECHAIN_RIGHT: usize = 114688;
const SIDECHAIN_CONNECTED: usize = 131072;

/// Read access to params, transport and sidechain.
///
/// In the wasm build it reads host memory. In native builds (unit tests) it reads
/// values you hand it with [`Host::from_values`].
pub struct Host<'a> {
    source: Source<'a>,
}

enum Source<'a> {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Memory,
    Values {
        params: &'a [f32],
        transport: Transport,
        sidechain: Option<(&'a [f32], &'a [f32])>,
    },
}

/// The song's tempo and position at the start of the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub tempo_bpm: f64,
    pub samples_per_quarter: f64,
    /// Song position in quarter notes. `None` while stopped.
    pub position_quarters: Option<f64>,
}

impl<'a> Host<'a> {
    /// Reads the real host memory. Only meaningful inside the wasm module.
    #[doc(hidden)]
    pub fn memory() -> Host<'static> {
        Host {
            source: Source::Memory,
        }
    }

    /// A host for tests: `params[id]` is the plain value of param `id`.
    pub fn from_values(params: &'a [f32], transport: Transport) -> Self {
        Host {
            source: Source::Values {
                params,
                transport,
                sidechain: None,
            },
        }
    }

    /// The same test host with a sidechain connected: `sidechain(frames)` then returns
    /// the first `frames` samples of `left` and `right`, as the host's region would
    /// hold them for this block.
    pub fn with_sidechain(self, left: &'a [f32], right: &'a [f32]) -> Self {
        match self.source {
            Source::Values {
                params, transport, ..
            } => Host {
                source: Source::Values {
                    params,
                    transport,
                    sidechain: Some((left, right)),
                },
            },
            Source::Memory => self,
        }
    }

    /// The plain value of param `id`: already curved, snapped and clamped by the host,
    /// in the units of `plugin.json`.
    pub fn param(&self, id: u32) -> f32 {
        match &self.source {
            Source::Memory => {
                let address = if id < 64 {
                    PARAMS_LOW + 4 * id as usize
                } else {
                    PARAMS_HIGH + 4 * (id as usize - 64)
                };
                // SAFETY: the host writes every param slot before each block, and the
                // address range is part of our own (exported) memory.
                unsafe { read::<f32>(address) }
            }
            Source::Values { params, .. } => params.get(id as usize).copied().unwrap_or(0.0),
        }
    }

    pub fn transport(&self) -> Transport {
        match &self.source {
            // SAFETY: the transport block is written before each block.
            Source::Memory => unsafe {
                let playing = read::<i32>(PLAYING) != 0;
                Transport {
                    tempo_bpm: read::<f64>(TEMPO),
                    samples_per_quarter: read::<f64>(SAMPLES_PER_QUARTER),
                    position_quarters: playing.then(|| read::<f64>(POSITION)),
                }
            },
            Source::Values { transport, .. } => *transport,
        }
    }

    /// The sidechain input for this block, or `None` if nothing is connected. In a test
    /// host it is `None` unless [`Host::with_sidechain`] connected one.
    pub fn sidechain(&self, frames: usize) -> Option<(&[f32], &[f32])> {
        match &self.source {
            Source::Memory => {
                // SAFETY: our initial memory covers the sidechain region (see
                // .cargo/config.toml), so the host writes the flag before each block
                // and the buffers whenever it is set.
                unsafe {
                    if read::<i32>(SIDECHAIN_CONNECTED) == 0 {
                        return None;
                    }
                    let frames = frames.min(4096);
                    Some((
                        core::slice::from_raw_parts(SIDECHAIN_LEFT as *const f32, frames),
                        core::slice::from_raw_parts(SIDECHAIN_RIGHT as *const f32, frames),
                    ))
                }
            }
            Source::Values { sidechain, .. } => sidechain.map(|(left, right)| {
                let frames = frames.min(left.len()).min(right.len());
                (&left[..frames], &right[..frames])
            }),
        }
    }
}

/// Reads a value the host wrote. Volatile, so the compiler never caches it across blocks.
unsafe fn read<T: Copy>(address: usize) -> T {
    unsafe { core::ptr::read_volatile(address as *const T) }
}

/// The audio buffers of one block.
pub struct Audio<'a> {
    pub in_left: &'a [f32],
    pub in_right: &'a [f32],
    pub out_left: &'a mut [f32],
    pub out_right: &'a mut [f32],
}

impl Audio<'_> {
    /// Samples in this block (1..=4096).
    pub fn frames(&self) -> usize {
        self.out_left.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOPPED: Transport = Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24000.0,
        position_quarters: None,
    };

    #[test]
    fn a_test_host_has_no_sidechain_unless_one_is_connected() {
        let params = [0.0; 4];
        assert!(Host::from_values(&params, STOPPED).sidechain(64).is_none());

        let left = [0.25; 128];
        let right = [-0.5; 128];
        let host = Host::from_values(&params, STOPPED).with_sidechain(&left, &right);
        let (l, r) = host.sidechain(64).expect("connected");
        assert_eq!((l.len(), r.len()), (64, 64));
        assert_eq!((l[0], r[63]), (0.25, -0.5));
        // A block longer than the test signal gets what there is.
        assert_eq!(host.sidechain(4096).unwrap().0.len(), 128);
    }
}
