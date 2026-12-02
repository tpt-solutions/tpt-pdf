//! Phase 10.6 — table grid-overlay preview.
//!
//! Draws the cell outlines of detected tables on top of a rendered page, so a
//! user can check what [`tpt_pdf_intelligence::TableDetector`] found before
//! exporting it to CSV or XLSX. The overlay is a plain RGBA8 bitmap edit; the
//! PDF itself is not modified.

use tpt_pdf_core::object::Rect;
use tpt_pdf_core::{PdfDocument, PdfResult};
use tpt_pdf_intelligence::{Table, TextExtractor};
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

/// Default overlay colour: magenta, opaque. Stands out on text and rules.
pub const GRID_RGBA: [u8; 4] = [255, 0, 128, 255];

/// Draw a 1-pixel outline around every cell of `tables` onto `bitmap`.
///
/// `media_box` is the page's box in PDF points and `dpi` is the scale the
/// bitmap was rendered at, so PDF point `(x, y)` maps to pixel
/// `((x - x1) * s, (y2 - y) * s)` with `s = dpi / 72`. The y axis is flipped
/// because PDF origin is bottom-left and bitmaps are top-left. Pixels outside
/// the bitmap are clipped. Returns the number of cell outlines drawn.
pub fn draw_table_grid(
    bitmap: &mut Bitmap,
    media_box: &Rect,
    dpi: f64,
    tables: &[Table],
    color: [u8; 4],
) -> usize {
    let scale = dpi / 72.0;
    let mut drawn = 0;
    for table in tables {
        for row in &table.rows {
            for cell in row {
                let b = cell.bbox;
                let (x1, x2) = (b.x1.min(b.x2), b.x1.max(b.x2));
                let (y1, y2) = (b.y1.min(b.y2), b.y1.max(b.y2));
                // Device coordinates, top-left origin.
                let px1 = ((x1 - media_box.x1) * scale).round() as i64;
                let px2 = ((x2 - media_box.x1) * scale).round() as i64;
                let py1 = ((media_box.y2 - y2) * scale).round() as i64;
                let py2 = ((media_box.y2 - y1) * scale).round() as i64;
                draw_outline(bitmap, px1, py1, px2, py2, color);
                drawn += 1;
            }
        }
    }
    drawn
}

/// Outline the inclusive pixel rectangle `(x1, y1)..=(x2, y2)`.
fn draw_outline(bitmap: &mut Bitmap, x1: i64, y1: i64, x2: i64, y2: i64, color: [u8; 4]) {
    for x in x1..=x2 {
        set_pixel(bitmap, x, y1, color);
        set_pixel(bitmap, x, y2, color);
    }
    for y in y1..=y2 {
        set_pixel(bitmap, x1, y, color);
        set_pixel(bitmap, x2, y, color);
    }
}

fn set_pixel(bitmap: &mut Bitmap, x: i64, y: i64, color: [u8; 4]) {
    if x < 0 || y < 0 || x >= i64::from(bitmap.width) || y >= i64::from(bitmap.height) {
        return;
    }
    let index = (y as usize * bitmap.width as usize + x as usize) * 4;
    if let Some(px) = bitmap.data.get_mut(index..index + 4) {
        px.copy_from_slice(&color);
    }
}

/// Detect tables on one page (1-indexed), render the page at `dpi`, and draw
/// the table grid over it. Returns the bitmap and the number of cells drawn.
/// A page with no detected tables returns the plain render and `0`.
pub fn table_grid_preview(
    doc: &PdfDocument,
    page_1_indexed: usize,
    dpi: f64,
) -> PdfResult<(Bitmap, usize)> {
    let page = doc.get_page(page_1_indexed)?;
    let tables = TextExtractor::new()
        .with_table_detection(true)
        .extract_tables(&page, doc)?;
    let mut bitmap = PageRenderer::new().render_to_bitmap(doc, &page, dpi)?;
    let cells = draw_table_grid(&mut bitmap, page.media_box(), dpi, &tables, GRID_RGBA);
    Ok((bitmap, cells))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_pdf_intelligence::TableCell;

    fn cell(x1: f64, y1: f64, x2: f64, y2: f64) -> TableCell {
        TableCell {
            text: String::new(),
            bbox: Rect { x1, y1, x2, y2 },
            row_span: 1,
            col_span: 1,
            is_bold: false,
            is_italic: false,
            font: String::new(),
            font_size: 10.0,
        }
    }

    fn white(width: u32, height: u32) -> Bitmap {
        Bitmap {
            width,
            height,
            data: vec![255; (width * height * 4) as usize],
        }
    }

    fn pixel(b: &Bitmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * b.width + x) * 4) as usize;
        [b.data[i], b.data[i + 1], b.data[i + 2], b.data[i + 3]]
    }

    #[test]
    fn cell_outline_lands_on_the_mapped_pixels() {
        // 100 x 100 pt page at 72 dpi, so one point is one pixel.
        let media = Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 100.0,
            y2: 100.0,
        };
        // Cell from (10, 10) to (50, 40) in PDF space. In device space the
        // top edge is y = 100 - 40 = 60 and the bottom edge is y = 90.
        let table = Table {
            bbox: Rect {
                x1: 10.0,
                y1: 10.0,
                x2: 50.0,
                y2: 40.0,
            },
            rows: vec![vec![cell(10.0, 10.0, 50.0, 40.0)]],
            has_header: false,
        };
        let mut b = white(100, 100);
        let drawn = draw_table_grid(&mut b, &media, 72.0, &[table], GRID_RGBA);
        assert_eq!(drawn, 1);
        assert_eq!(pixel(&b, 10, 75), GRID_RGBA, "left edge");
        assert_eq!(pixel(&b, 50, 75), GRID_RGBA, "right edge");
        assert_eq!(pixel(&b, 30, 60), GRID_RGBA, "top edge");
        assert_eq!(pixel(&b, 30, 90), GRID_RGBA, "bottom edge");
        assert_eq!(
            pixel(&b, 30, 75),
            [255, 255, 255, 255],
            "interior stays white"
        );
        assert_eq!(
            pixel(&b, 5, 75),
            [255, 255, 255, 255],
            "outside stays white"
        );
    }

    #[test]
    fn scale_follows_dpi_and_media_box_offset() {
        // Media box starts at (100, 100); at 144 dpi the scale is 2.
        let media = Rect {
            x1: 100.0,
            y1: 100.0,
            x2: 200.0,
            y2: 200.0,
        };
        let table = Table {
            bbox: Rect {
                x1: 110.0,
                y1: 110.0,
                x2: 120.0,
                y2: 120.0,
            },
            rows: vec![vec![cell(110.0, 110.0, 120.0, 120.0)]],
            has_header: false,
        };
        let mut b = white(200, 200);
        draw_table_grid(&mut b, &media, 144.0, &[table], GRID_RGBA);
        // x: (110 - 100) * 2 = 20 ; y: (200 - 120) * 2 = 160
        assert_eq!(pixel(&b, 20, 170), GRID_RGBA);
        assert_eq!(pixel(&b, 40, 170), GRID_RGBA);
    }

    #[test]
    fn outline_outside_the_bitmap_is_clipped_not_panicking() {
        let media = Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 50.0,
            y2: 50.0,
        };
        let table = Table {
            bbox: Rect {
                x1: -20.0,
                y1: -20.0,
                x2: 80.0,
                y2: 80.0,
            },
            rows: vec![vec![cell(-20.0, -20.0, 80.0, 80.0)]],
            has_header: false,
        };
        let mut b = white(50, 50);
        assert_eq!(
            draw_table_grid(&mut b, &media, 72.0, &[table], GRID_RGBA),
            1
        );
    }

    #[test]
    fn preview_on_a_page_without_tables_returns_the_plain_render() {
        let doc = tpt_pdf_core::PdfDocument::load(&crate::fixtures::simple()).unwrap();
        let (bitmap, cells) = table_grid_preview(&doc, 1, 72.0).unwrap();
        assert_eq!(cells, 0);
        assert!(bitmap.width > 0 && bitmap.height > 0);
    }
}
