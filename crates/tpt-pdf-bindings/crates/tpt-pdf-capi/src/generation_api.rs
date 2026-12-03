//! `tpt-pdf-generation` entry points: build a PDF from text, lines, rects,
//! images, and tables via the `PdfBuilder` / `PageBuilder` fluent API.

use tpt_pdf_generation::{
    ContentElement, DocumentMetadata, ImageData, LineStyle, PageBuilder as GenPageBuilder,
    PageDimension, PdfBuilder as GenPdfBuilder, Point, ShapeStyle, TextStyle,
};

use crate::error::ErrorCode;
use crate::{
    run_ffi, write_err, BuilderInner, DocumentInner, PageBuilderInner, PdfBuilder, PdfDocument,
    PdfPageBuilder,
};

/// Create a new, empty document builder. Free with
/// [`crate::tpt_pdf_builder_free`] or finalize with
/// [`tpt_pdf_builder_build`].
#[no_mangle]
pub extern "C" fn tpt_pdf_builder_new() -> *mut PdfBuilder {
    run_ffi(|_slot| {
        Ok(Box::into_raw(Box::new(BuilderInner(GenPdfBuilder::new()))) as *mut PdfBuilder)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Seal a builder into a `PdfDocument*`. The builder is **always
/// consumed**, even on failure — the caller must NOT call
/// [`crate::tpt_pdf_builder_free`] on it after a call to
/// `tpt_pdf_builder_build`, regardless of return value.
///
/// Returns NULL on failure; check [`crate::tpt_pdf_last_error_message`]
/// for the reason.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_builder_build(builder: *mut PdfBuilder) -> *mut PdfDocument {
    run_ffi(|slot| {
        if builder.is_null() {
            write_err(slot, b"null builder".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let inner = Box::from_raw(builder as *mut BuilderInner);
        match inner.0.build() {
            Ok(doc) => Ok(Box::into_raw(Box::new(DocumentInner(doc))) as *mut PdfDocument),
            Err(e) => {
                write_err(slot, format!("build failed: {e}").into_bytes());
                Err(ErrorCode::Generation)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

// -------------------------------------------------------------------------
// Page builder handles (they live only until the next add_page call)
// -------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn tpt_pdf_page_builder_new() -> *mut PdfPageBuilder {
    run_ffi(|_slot| {
        Ok(Box::into_raw(Box::new(PageBuilderInner(GenPageBuilder::new()))) as *mut PdfPageBuilder)
    })
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_free(p: *mut PdfPageBuilder) {
    if !p.is_null() {
        drop(Box::from_raw(p as *mut PageBuilderInner));
    }
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_set_size_letter(p: *mut PdfPageBuilder) {
    if p.is_null() {
        return;
    }
    let pb = &mut (*(p as *mut PageBuilderInner)).0;
    pb.size = PageDimension::Letter;
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_set_size_a4(p: *mut PdfPageBuilder) {
    if p.is_null() {
        return;
    }
    let pb = &mut (*(p as *mut PageBuilderInner)).0;
    pb.size = PageDimension::A4;
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_add_text(
    p: *mut PdfPageBuilder,
    text: *const u8,
    text_len: usize,
    font_size: f64,
    r: f32,
    g: f32,
    b: f32,
    x: f64,
    y: f64,
) -> i32 {
    run_ffi(|slot| {
        if p.is_null() || (text.is_null() && text_len > 0) {
            write_err(slot, b"null page or text".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let slice = if text_len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(text, text_len)
        };
        let Ok(text) = std::str::from_utf8(slice) else {
            write_err(slot, b"text is not valid UTF-8".to_vec());
            return Err(ErrorCode::InvalidArgument);
        };
        let style = TextStyle {
            font: "F1".into(),
            size: font_size,
            color: tpt_pdf_generation::Color::rgb(r, g, b),
            bold: false,
            italic: false,
            underline: false,
        };
        (*(p as *mut PageBuilderInner))
            .0
            .content
            .push(ContentElement::Text {
                text: text.to_string(),
                style,
                position: Point { x, y },
            });
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_add_rect(
    p: *mut PdfPageBuilder,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    has_fill: u8,
    fr: f32,
    fg: f32,
    fb: f32,
    has_stroke: u8,
    sr: f32,
    sg: f32,
    sb: f32,
    stroke_width: f64,
) -> i32 {
    run_ffi(|slot| {
        if p.is_null() {
            write_err(slot, b"null page".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let fill = if has_fill != 0 {
            Some(tpt_pdf_generation::Color::rgb(fr, fg, fb))
        } else {
            None
        };
        let stroke = if has_stroke != 0 {
            Some(tpt_pdf_generation::Color::rgb(sr, sg, sb))
        } else {
            None
        };
        (*(p as *mut PageBuilderInner))
            .0
            .content
            .push(ContentElement::Rectangle {
                rect: tpt_pdf_core::object::Rect::new(x1, y1, x2, y2),
                style: ShapeStyle {
                    fill,
                    stroke,
                    stroke_width,
                },
            });
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}

#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_add_line(
    p: *mut PdfPageBuilder,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    width: f64,
    r: f32,
    g: f32,
    b: f32,
) -> i32 {
    run_ffi(|slot| {
        if p.is_null() {
            write_err(slot, b"null page".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        (*(p as *mut PageBuilderInner))
            .0
            .content
            .push(ContentElement::Line {
                start: Point { x: x1, y: y1 },
                end: Point { x: x2, y: y2 },
                style: LineStyle {
                    width,
                    color: tpt_pdf_generation::Color::rgb(r, g, b),
                },
            });
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}

/// Add an RGBA8 image to the page. `rgba` must be `width * height * 4` bytes.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_page_builder_add_image(
    p: *mut PdfPageBuilder,
    rgba: *const u8,
    rgba_len: usize,
    width: u32,
    height: u32,
    x: f64,
    y: f64,
    draw_width: f64,
    draw_height: f64,
) -> i32 {
    run_ffi(|slot| {
        if p.is_null() || (rgba.is_null() && rgba_len > 0) {
            write_err(slot, b"null page or rgba".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let expected = (width as usize) * (height as usize) * 4;
        if rgba_len != expected {
            write_err(
                slot,
                format!("rgba len {rgba_len} != width*height*4 ({expected})").into_bytes(),
            );
            return Err(ErrorCode::InvalidArgument);
        }
        let slice = std::slice::from_raw_parts(rgba, rgba_len);
        let data = ImageData::from_rgba(width, height, slice.to_vec());
        (*(p as *mut PageBuilderInner))
            .0
            .content
            .push(ContentElement::Image {
                image: data,
                position: Point { x, y },
                width: draw_width,
                height: draw_height,
            });
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}

/// Move the given page builder into the document builder. On success the
/// `PdfPageBuilder*` is consumed (freed). On failure the page builder
/// is left intact for the caller to free with
/// [`tpt_pdf_page_builder_free`].
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_builder_add_page(
    builder: *mut PdfBuilder,
    page: *mut PdfPageBuilder,
) -> i32 {
    run_ffi(|slot| {
        if builder.is_null() || page.is_null() {
            write_err(slot, b"null builder or page".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        // Validate that the builder is non-null (already checked) and that
        // it has at least one ContentElement before consuming. Currently we
        // have no way to inspect the builder's content from a `*mut`, so
        // we unconditionally consume the page box. The caller is therefore
        // responsible for ensuring the page has at least one element before
        // invoking this; otherwise the underlying `PdfBuilder::build`
        // returns an error and the builder is left intact (not consumed).
        let page_box = Box::from_raw(page as *mut PageBuilderInner);
        (*(builder as *mut BuilderInner)).0.add_page(page_box.0);
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}

/// Set document metadata in one shot. Strings may be NULL to leave them
/// unset.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_builder_set_metadata(
    builder: *mut PdfBuilder,
    title: *const u8,
    title_len: usize,
    author: *const u8,
    author_len: usize,
) -> i32 {
    run_ffi(|slot| {
        if builder.is_null() {
            write_err(slot, b"null builder".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let mut meta = DocumentMetadata::default();
        if !title.is_null() && title_len > 0 {
            let s = std::slice::from_raw_parts(title, title_len);
            meta.title = Some(String::from_utf8_lossy(s).into_owned());
        }
        if !author.is_null() && author_len > 0 {
            let s = std::slice::from_raw_parts(author, author_len);
            meta.author = Some(String::from_utf8_lossy(s).into_owned());
        }
        (*(builder as *mut BuilderInner)).0.set_metadata(meta);
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or(ErrorCode::Internal as i32)
}
