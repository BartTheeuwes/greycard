//! The capture modes read from a Canon maker note (a CR3's CMT3 box, a
//! TIFF), which decide whether a frame takes the headroom over its
//! white; and what a TIFF says of itself, which Edit in asks of a file a
//! raw tool wrote. Never a panic, and the same answer twice. The note alone, not
//! a whole CR3: the box walk to it is rawler's, which the decoder has
//! already run on the same bytes, and which sizes a value by the count
//! it is given (a fuzzed count asks it for gigabytes). The same bytes
//! go to the style reader as a whole file and as a Ricoh GR's maker
//! note alone, and to the GR's debug lines, and to the camera's own white
//! balance presets as a CR3's CTMD sample and as a CR2.
#![no_main]

use greycard_core::decode::style::{
    camera_style_bytes, canon_modes_of_note, ricoh_style_of_note, style_debug_stream,
    tiff_identity_stream,
};
use greycard_core::decode::{canon_whites_of_cr2, canon_whites_of_ctmd};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    assert_eq!(canon_modes_of_note(data), canon_modes_of_note(data));
    let _ = tiff_identity_stream(std::io::Cursor::new(data));
    let _ = camera_style_bytes(data);
    let _ = ricoh_style_of_note(data);
    let _ = style_debug_stream(std::io::Cursor::new(data));
    let whites = canon_whites_of_ctmd(data);
    let cr2 = canon_whites_of_cr2(data).unwrap_or_default();
    for gains in whites.each().into_iter().chain(cr2.each()).flatten() {
        assert!(gains.iter().all(|v| (0.1..=10.0).contains(v)));
    }
});
