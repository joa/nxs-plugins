//! Buffers the UI can see (DSP → UI), such as an oscilloscope trace.
//!
//! The host copies every exposed buffer between blocks and sends it to the UI about 30
//! times a second. Limits: 16 buffers and 2048 floats in total per plugin.

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn hostExposeBuffer(
        name_ptr: *const u8,
        name_len: i32,
        ptr: *const f32,
        float_count: i32,
    ) -> i32;
}

/// A fixed-size block of floats that the UI receives under `name`.
///
/// Create it in [`Plugin::new`](crate::Plugin::new): the host only accepts
/// registrations during `init`. The memory is allocated once and never moves, which is
/// what lets the host keep reading it.
pub struct SharedBuffer {
    data: Box<[f32]>,
}

impl SharedBuffer {
    /// `name` is 1..=32 characters from `[A-Za-z0-9_-]`. Whether the host accepted it is
    /// returned alongside, but the buffer works either way.
    pub fn expose(name: &str, len: usize) -> (Self, bool) {
        let data = vec![0.0_f32; len].into_boxed_slice();
        let accepted = register(name, &data);
        (Self { data }, accepted)
    }

    pub fn as_slice(&self) -> &[f32] {
        &self.data
    }

    pub fn as_mut_slice(&mut self) -> &mut [f32] {
        &mut self.data
    }
}

#[cfg(target_arch = "wasm32")]
fn register(name: &str, data: &[f32]) -> bool {
    // SAFETY: plain pointer/length pairs into our own memory; the host copies the name.
    unsafe {
        hostExposeBuffer(
            name.as_ptr(),
            name.len() as i32,
            data.as_ptr(),
            data.len() as i32,
        ) == 1
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn register(_name: &str, _data: &[f32]) -> bool {
    true
}

/// An oscilloscope tap: captures a window of audio that starts at a rising zero
/// crossing, so a steady wave stands still in the UI instead of scrolling.
///
/// The exposed buffer is only replaced once a whole window is captured, so the UI never
/// sees half of one trace and half of the next. Silence or DC never cross zero; after a
/// while the scope captures anyway, so the trace still settles to a flat line.
pub struct Scope {
    shared: SharedBuffer,
    staging: Box<[f32]>,
    state: Capture,
    previous: f32,
    waiting: usize,
}

enum Capture {
    /// Waiting for the signal to cross zero going up.
    Armed,
    /// Writing into `staging`; the value is how many samples are filled.
    Recording(usize),
}

impl Scope {
    pub fn new(name: &str, len: usize) -> Self {
        let (shared, _) = SharedBuffer::expose(name, len);
        Self {
            shared,
            staging: vec![0.0; len].into_boxed_slice(),
            state: Capture::Armed,
            previous: 0.0,
            waiting: 0,
        }
    }

    /// Feeds one block of audio.
    pub fn write(&mut self, samples: &[f32]) {
        let len = self.staging.len();
        for &sample in samples {
            match self.state {
                Capture::Armed => {
                    let crossed = self.previous <= 0.0 && sample > 0.0;
                    self.waiting += 1;
                    if crossed || self.waiting > 4 * len {
                        self.staging[0] = sample;
                        self.state = Capture::Recording(1);
                        self.waiting = 0;
                    }
                }
                Capture::Recording(filled) => {
                    self.staging[filled] = sample;
                    if filled + 1 == len {
                        self.shared.as_mut_slice().copy_from_slice(&self.staging);
                        self.state = Capture::Armed;
                    } else {
                        self.state = Capture::Recording(filled + 1);
                    }
                }
            }
            self.previous = sample;
        }
    }

    /// The last complete trace.
    pub fn trace(&self) -> &[f32] {
        self.shared.as_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_starts_on_rising_zero_crossing() {
        let mut scope = Scope::new("scope", 8);
        let wave: Vec<f32> = (0..64).map(|i| ((i as f32 + 0.5) * 0.4).sin()).collect();
        scope.write(&wave);
        let trace = scope.trace();
        assert!(
            trace[0] > 0.0 && trace[0] < 0.5,
            "starts just after zero: {trace:?}"
        );
        assert!(trace[1] > trace[0], "rising");
    }

    #[test]
    fn scope_settles_on_silence() {
        let mut scope = Scope::new("scope", 8);
        scope.write(&[0.5; 8]);
        scope.write(&[0.0; 100]);
        assert!(scope.trace().iter().all(|&s| s == 0.0));
    }
}
