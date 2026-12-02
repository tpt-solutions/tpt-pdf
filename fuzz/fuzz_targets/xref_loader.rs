#![no_main]

use libfuzzer_sys::fuzz_target;

// Exercises the cross-reference parser directly and the full loader, which
// walks xref tables, xref streams and trailers. Neither may panic.
fuzz_target!(|data: &[u8]| {
    let _ = tpt_pdf_core::xref::parse_xref(data);
    let _ = tpt_pdf_core::xref::find_xref_offset(data);
    let _ = tpt_pdf_core::PdfDocument::load(data);
});
