#![no_main]

use libfuzzer_sys::fuzz_target;

// Feeds arbitrary bytes to the content-stream operator parser and to the
// text-block extractor built on top of it. Neither may panic.
fuzz_target!(|data: &[u8]| {
    if let Ok(stream) = tpt_pdf_intelligence::content_stream::parse_content_stream(data) {
        let _ = tpt_pdf_intelligence::extract_blocks_from_operators(
            &stream.operators,
            &tpt_pdf_core::object::Rect {
                x1: 0.0,
                y1: 0.0,
                x2: 612.0,
                y2: 792.0,
            },
        );
    }
});
