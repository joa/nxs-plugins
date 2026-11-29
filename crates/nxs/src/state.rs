//! Custom state (DSP side): one JSON object per device, saved with the project.
//!
//! The UI writes it with `vstSetCustomState`; the host then calls `onStateChanged`
//! between blocks, and only there may the DSP read it. Keys are the object's top-level
//! keys. A string value arrives as its raw text, anything else as JSON text.
//!
//! Reading never allocates: [`State::string`] copies into a buffer you own.

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn getStateString(key_ptr: *const u8, key_len: i32, out_ptr: *mut u8, out_cap: i32) -> i32;
    fn getStateInt(key_ptr: *const u8, key_len: i32, default: i32) -> i32;
}

/// Read access to the custom state, valid only inside [`Plugin::state_changed`](crate::Plugin::state_changed).
pub struct State<'a> {
    source: Source<'a>,
}

enum Source<'a> {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Host,
    /// For tests: (key, value as the host would deliver it).
    Values(&'a [(&'a str, &'a str)]),
}

impl<'a> State<'a> {
    #[doc(hidden)]
    pub fn host() -> State<'static> {
        State {
            source: Source::Host,
        }
    }

    /// A state for tests. Values are given as the host delivers them: raw text for
    /// strings, JSON text for numbers, arrays and objects.
    pub fn from_values(values: &'a [(&'a str, &'a str)]) -> Self {
        State {
            source: Source::Values(values),
        }
    }

    /// Copies the value of `key` into `out` and returns the filled part, or `None` if
    /// the key is missing. Values longer than `out` are cut off (possibly mid-character).
    pub fn string<'b>(&self, key: &str, out: &'b mut [u8]) -> Option<&'b [u8]> {
        let written = match &self.source {
            Source::Host => host_string(key, out),
            Source::Values(values) => {
                let (_, value) = values.iter().find(|(k, _)| *k == key)?;
                let n = value.len().min(out.len());
                out[..n].copy_from_slice(&value.as_bytes()[..n]);
                n as i32
            }
        };
        (written >= 0).then(|| &out[..written as usize])
    }

    /// The number at `key`, truncated toward zero, or `default` if it is missing or
    /// not a number.
    pub fn int(&self, key: &str, default: i32) -> i32 {
        match &self.source {
            Source::Host => host_int(key, default),
            Source::Values(values) => values
                .iter()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v.trim().parse::<f64>().ok())
                .map_or(default, |v| v.trunc() as i32),
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn host_string(key: &str, out: &mut [u8]) -> i32 {
    // SAFETY: key and out are valid ranges of our own memory; the host writes at most
    // `out.len()` bytes into `out`. Only called from `onStateChanged`.
    unsafe {
        getStateString(
            key.as_ptr(),
            key.len() as i32,
            out.as_mut_ptr(),
            out.len() as i32,
        )
    }
}

#[cfg(target_arch = "wasm32")]
fn host_int(key: &str, default: i32) -> i32 {
    // SAFETY: as above.
    unsafe { getStateInt(key.as_ptr(), key.len() as i32, default) }
}

#[cfg(not(target_arch = "wasm32"))]
fn host_string(_key: &str, _out: &mut [u8]) -> i32 {
    -1
}

#[cfg(not(target_arch = "wasm32"))]
fn host_int(_key: &str, default: i32) -> i32 {
    default
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_test_values_without_allocating_into_a_fixed_buffer() {
        let values = [("steps", "[1,2,3]"), ("rate", "3.7")];
        let state = State::from_values(&values);
        let mut buffer = [0_u8; 4];
        assert_eq!(state.string("steps", &mut buffer), Some(&b"[1,2"[..]));
        assert_eq!(state.string("missing", &mut buffer), None);
        assert_eq!(state.int("rate", 0), 3);
        assert_eq!(state.int("steps", 9), 9);
    }
}
