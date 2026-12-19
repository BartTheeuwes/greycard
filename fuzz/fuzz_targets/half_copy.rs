//! A raw's bytes to whether it looks half-copied, its directories
//! walked for its raw data: never a panic, whatever they say.
#![no_main]

use greycard_core::decode::half_copied_from;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = half_copied_from(data);
});
