//! End-to-end smoke test that drives the C ABI the same way the
//! `examples/c_smoke.c` program does. The capi crate exposes the
//! `extern "C"` ABI as Rust items (with `#[no_mangle]` and
//! `extern "C"`), so the test below exercises the exact same
//! exported symbols a C client would call. The companion program in
//! `examples/c_smoke.c` runs the same sequence against the same
//! compiled library when a C toolchain is available.
//!
//! On platforms without a C compiler this test stands in for the C
//! smoke test; both run on machines where `cl.exe` or `gcc` is
//! installed.

use std::ffi::CStr;

/// Direct `extern "C"` bindings to the capi's public symbols.
/// These must stay byte-for-byte identical to `tpt_pdf.h` — if you
/// change a signature here, regenerate the header with `cbindgen`.
#[repr(C)]
pub struct TptPdfPdfDocument {
    _private: [u8; 0],
}
#[repr(C)]
pub struct TptPdfPdfBuilder {
    _private: [u8; 0],
}
#[repr(C)]
pub struct TptPdfPdfPageBuilder {
    _private: [u8; 0],
}

// Pull the capi crate in as a dependency so its `extern "C"` symbols
// are linked into the test binary by the Rust build system, not the
// system C linker. The test still calls them through the FFI
// declarations above (instead of the Rust wrappers) to mirror what a
// C client would do.
extern "C" {
    fn tpt_pdf_version() -> *const u8;
    fn tpt_pdf_builder_new() -> *mut TptPdfPdfBuilder;
    fn tpt_pdf_builder_set_metadata(
        builder: *mut TptPdfPdfBuilder,
        title: *const u8,
        title_len: usize,
        author: *const u8,
        author_len: usize,
    ) -> i32;
    fn tpt_pdf_page_builder_new() -> *mut TptPdfPdfPageBuilder;
    fn tpt_pdf_page_builder_set_size_a4(p: *mut TptPdfPdfPageBuilder);
    fn tpt_pdf_page_builder_add_text(
        p: *mut TptPdfPdfPageBuilder,
        text: *const u8,
        text_len: usize,
        font_size: f64,
        r: f32,
        g: f32,
        b: f32,
        x: f64,
        y: f64,
    ) -> i32;
    fn tpt_pdf_builder_add_page(
        builder: *mut TptPdfPdfBuilder,
        page: *mut TptPdfPdfPageBuilder,
    ) -> i32;
    fn tpt_pdf_builder_build(builder: *mut TptPdfPdfBuilder) -> *mut TptPdfPdfDocument;
    fn tpt_pdf_document_page_count(doc: *mut TptPdfPdfDocument) -> i64;
    fn tpt_pdf_document_save(doc: *mut TptPdfPdfDocument, out_len: *mut usize) -> *mut u8;
    fn tpt_pdf_document_save_to_file(
        doc: *mut TptPdfPdfDocument,
        path: *const u8,
    ) -> i32;
    fn tpt_pdf_document_load(data: *const u8, len: usize) -> *mut TptPdfPdfDocument;
    fn tpt_pdf_document_free(doc: *mut TptPdfPdfDocument);
    fn tpt_pdf_buffer_free(ptr: *mut u8, len: usize);
    fn tpt_pdf_string_free(ptr: *mut u8);
    fn tpt_pdf_last_error_message() -> *mut u8;
}

unsafe fn last_err_string() -> String {
    let ptr = tpt_pdf_last_error_message();
    if ptr.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(ptr as *const i8)
        .to_string_lossy()
        .into_owned();
    tpt_pdf_string_free(ptr);
    s
}

#[test]
fn c_abi_round_trip_smoke() {
    // Force the capi crate to be linked even though we never name its
    // symbols directly. Without this touch, the linker might prune the
    // entire crate and leave the extern declarations above dangling.
    let _ = tpt_pdf_capi::tpt_pdf_version;

    unsafe {
        let v = tpt_pdf_version();
        assert!(!v.is_null());
        let version = CStr::from_ptr(v as *const i8)
            .to_str()
            .expect("version is utf-8");
        assert!(!version.is_empty());

        let builder = tpt_pdf_builder_new();
        assert!(!builder.is_null(), "builder_new failed: {}", last_err_string());

        let rc = tpt_pdf_builder_set_metadata(
            builder,
            b"Smoke".as_ptr(),
            5,
            b"tpt-pdf".as_ptr(),
            7,
        );
        assert_eq!(rc, 0, "set_metadata failed: {}", last_err_string());

        let page = tpt_pdf_page_builder_new();
        assert!(!page.is_null());
        tpt_pdf_page_builder_set_size_a4(page);
        let rc = tpt_pdf_page_builder_add_text(
            page,
            b"Hello, tpt-pdf!".as_ptr(),
            15,
            12.0,
            0.0,
            0.0,
            0.0,
            50.0,
            750.0,
        );
        assert_eq!(rc, 0);
        let rc = tpt_pdf_builder_add_page(builder, page);
        assert_eq!(rc, 0);

        let doc = tpt_pdf_builder_build(builder);
        assert!(!doc.is_null(), "build failed: {}", last_err_string());

        let pages = tpt_pdf_document_page_count(doc);
        assert_eq!(pages, 1);

        let mut saved_len: usize = 0;
        let saved = tpt_pdf_document_save(doc, &mut saved_len);
        assert!(!saved.is_null());
        assert!(saved_len > 0);

        let saved_copy = std::slice::from_raw_parts(saved, saved_len).to_vec();
        tpt_pdf_buffer_free(saved, saved_len);
        tpt_pdf_document_free(doc);

        let reloaded = tpt_pdf_document_load(saved_copy.as_ptr(), saved_copy.len());
        assert!(!reloaded.is_null(), "load failed: {}", last_err_string());
        assert_eq!(tpt_pdf_document_page_count(reloaded), 1);

        let tmp = std::env::temp_dir().join("tpt_pdf_capi_smoke.pdf");
        let path_str = tmp.to_string_lossy().into_owned();
        let path_bytes = std::ffi::CString::new(path_str.clone()).unwrap();
        let rc = tpt_pdf_document_save_to_file(
            reloaded,
            path_bytes.as_ptr() as *const u8,
        );
        assert_eq!(rc, 0, "save_to_file failed: {}", last_err_string());
        tpt_pdf_document_free(reloaded);

        let bytes = std::fs::read(&tmp).expect("smoke file should exist");
        assert!(!bytes.is_empty());
        assert_eq!(&bytes[..5], b"%PDF-");
        let _ = std::fs::remove_file(&tmp);

        let e = last_err_string();
        assert!(e.is_empty(), "stray error after clean run: {e}");
    }
}