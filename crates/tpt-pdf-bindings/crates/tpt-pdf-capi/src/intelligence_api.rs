//! `tpt-pdf-intelligence` entry points: text/table extraction and the
//! `FormatConverter` Markdown/HTML/JSON producers.

use tpt_pdf_intelligence::{FormatConverter, TextExtractor};

use crate::error::ErrorCode;
use crate::{bytes_to_c_string, run_ffi, write_err, DocumentInner, PdfDocument};

/// Extract plain text from a single page (1-indexed). Caller frees with
/// [`crate::tpt_pdf_string_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_extract_page_text(
    doc: *mut PdfDocument,
    page_number: usize,
) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let extractor = TextExtractor::new();
        match extractor.extract_to_string(&page, doc_ref) {
            Ok(s) => Ok(bytes_to_c_string(s.into_bytes())),
            Err(e) => {
                write_err(slot, format!("extract failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Extract a single page's text as Markdown (headings derived from font
/// size, lists/tables handled by `FormatConverter`). Caller frees with
/// [`crate::tpt_pdf_string_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_extract_page_markdown(
    doc: *mut PdfDocument,
    page_number: usize,
) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let extractor = TextExtractor::new();
        match extractor.extract_to_markdown(&page, doc_ref) {
            Ok(s) => Ok(bytes_to_c_string(s.into_bytes())),
            Err(e) => {
                write_err(slot, format!("extract failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Extract a single page's text as HTML. Caller frees with
/// [`crate::tpt_pdf_string_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_extract_page_html(
    doc: *mut PdfDocument,
    page_number: usize,
) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let extractor = TextExtractor::new();
        match extractor.extract_to_html(&page, doc_ref) {
            Ok(s) => Ok(bytes_to_c_string(s.into_bytes())),
            Err(e) => {
                write_err(slot, format!("extract failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Convert the entire document to Markdown via `FormatConverter`. Caller
/// frees with [`crate::tpt_pdf_string_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_to_markdown(doc: *mut PdfDocument) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        match FormatConverter::pdf_to_markdown(&(*(doc as *mut DocumentInner)).0) {
            Ok(s) => Ok(bytes_to_c_string(s.into_bytes())),
            Err(e) => {
                write_err(slot, format!("pdf_to_markdown failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Convert the entire document to HTML via `FormatConverter`. Caller frees
/// with [`crate::tpt_pdf_string_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_to_html(doc: *mut PdfDocument) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        match FormatConverter::pdf_to_html(&(*(doc as *mut DocumentInner)).0) {
            Ok(s) => Ok(bytes_to_c_string(s.into_bytes())),
            Err(e) => {
                write_err(slot, format!("pdf_to_html failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Serialize the entire document to JSON (per-page text + blocks + tables).
/// Caller frees with [`crate::tpt_pdf_string_free`]. Returns NULL on
/// failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_to_json(doc: *mut PdfDocument) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        match FormatConverter::pdf_to_json(&(*(doc as *mut DocumentInner)).0) {
            Ok(value) => Ok(bytes_to_c_string(value.to_string().into_bytes())),
            Err(e) => {
                write_err(slot, format!("pdf_to_json failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Description of one detected table. Flat, value-typed, FFI-friendly.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TableRect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub has_header: u8,
    pub row_count: u32,
    pub col_count: u32,
}

/// Header describing an array of tables returned for a page.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TablesHeader {
    pub count: usize,
    /// Total number of `(row, col)` cell slots across all tables. Use this
    /// to allocate the receiving `text_ptrs` array.
    pub cell_count: usize,
}

/// Extract the tables on a single page (1-indexed).
///
/// Two allocations are returned, both owned by the caller and freed with
/// [`crate::tpt_pdf_buffer_free`]:
///
/// 1. `tables_ptr` — `count` contiguous [`TableRect`] entries.
/// 2. `text_storage_ptr` — one byte buffer holding every cell text, all
///    individually NUL-terminated in encoding order.
/// 3. `text_offsets` — `cell_count` `uint32_t` byte offsets into
///    `text_storage_ptr` (each cell is `(text_storage[off..off_i32],
///    text_storage[off_i32..off_next_i32])` for the previous offset's
///    NUL boundary).
///
/// On error, all three out pointers are set to null.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_extract_page_tables(
    doc: *mut PdfDocument,
    page_number: usize,
    header: *mut TablesHeader,
    tables_ptr: *mut *mut u8,
    tables_len: *mut usize,
    text_storage_ptr: *mut *mut u8,
    text_storage_len: *mut usize,
    text_offsets_ptr: *mut *mut u32,
    text_offsets_len: *mut usize,
) -> i32 {
    run_ffi(|slot| {
        if doc.is_null() || header.is_null() {
            write_err(slot, b"null document or header".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let mut extractor = TextExtractor::new();
        extractor.set_table_detection(true);
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let tables = extractor.extract_tables(&page, doc_ref).map_err(|e| {
            write_err(slot, format!("extract_tables failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;

        let mut rects = Vec::with_capacity(tables.len());
        let mut cell_count = 0usize;
        let mut text_storage = Vec::new();
        let mut offsets = Vec::new();
        for t in &tables {
            let cols = t.rows.iter().map(|r| r.len()).max().unwrap_or(0);
            rects.push(TableRect {
                x1: t.bbox.x1,
                y1: t.bbox.y1,
                x2: t.bbox.x2,
                y2: t.bbox.y2,
                has_header: t.has_header as u8,
                row_count: t.rows.len() as u32,
                col_count: cols as u32,
            });
            for row in &t.rows {
                for cell in row {
                    offsets.push(text_storage.len() as u32);
                    text_storage.extend_from_slice(cell.text.as_bytes());
                    text_storage.push(0);
                    cell_count += 1;
                }
            }
        }

        *header = TablesHeader {
            count: rects.len(),
            cell_count,
        };

        if !tables_ptr.is_null() && !tables_len.is_null() {
            let mut buf = rects
                .into_iter()
                .flat_map(|r| {
                    let raw: [u8; std::mem::size_of::<TableRect>()] =
                        unsafe { std::mem::transmute(r) };
                    raw.to_vec()
                })
                .collect::<Vec<u8>>();
            let ptr = buf.as_mut_ptr();
            let len = buf.len();
            std::mem::forget(buf);
            *tables_ptr = ptr;
            *tables_len = len;
        }
        if !text_storage_ptr.is_null() && !text_storage_len.is_null() {
            let (ptr, len) = crate::slice_to_c_buffer(&text_storage);
            *text_storage_ptr = ptr;
            *text_storage_len = len;
        }
        if !text_offsets_ptr.is_null() && !text_offsets_len.is_null() {
            let mut buf = offsets;
            let ptr = buf.as_mut_ptr() as *mut u32;
            let len = buf.len();
            std::mem::forget(buf);
            *text_offsets_ptr = ptr;
            *text_offsets_len = len;
        }
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Parse as i32)
}