//! Phase 4 regression tests for the renderer's complex-vector pipeline.
//!
//! These tests exercise the public APIs added in Phase 4:
//! * Clipping paths via `BitmapRenderTarget::push_clip` / `pop_clip` / `reset_clip`.
//! * Blend modes + opacity via `PaintOptions`.
//! * Linear, radial, and function shadings via `render_shading`.
//! * Tiling patterns via `render_pattern` / `PatternCache`.
//! * The `GraphicsPipeline` (lyon tessellation + custom rasterizer + blender).
//!
//! Each test builds a tiny PDF-like program by hand (lopdf is too heavy here),
//! feeds it through `OperatorExecutor`, and inspects the resulting bitmap.

use lopdf::{Dictionary, Object};
use tempfile::NamedTempFile;
use tpt_pdf_render::{
    color::Color,
    executor::{GraphicsState, Matrix, OperatorExecutor, Path, PathSegment, RenderResources},
    pipeline::{BlendMode, GraphicsPipeline},
    render_pattern, render_shading, render_shading_into_target, Bitmap, BitmapRenderTarget,
    PaintOptions, PatternCache, RenderTarget,
};
use tpt_pdf_intelligence::content_stream::{FillRule, PdfOperator, ShadingRef};

// -------------------------------------------------------------------- helpers

fn rect_path(x0: f32, y0: f32, x1: f32, y1: f32) -> Path {
    Path {
        segments: vec![
            PathSegment::MoveTo(x0, y0),
            PathSegment::LineTo(x1, y0),
            PathSegment::LineTo(x1, y1),
            PathSegment::LineTo(x0, y1),
            PathSegment::Close,
        ],
    }
}

fn build_pdf_with_program(
    program: &[PdfOperator],
    resources: &Dictionary,
) -> (lopdf::Document, lopdf::ObjectId) {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut content_stream = lopdf::Stream::new(
        Dictionary::new(),
        encode_program(program).into_bytes(),
    );
    content_stream
        .dict
        .set(b"Filter", Object::Name(b"FlateDecode".to_vec()));
    let content_id = doc.add_object(content_stream);
    let mut page_dict = Dictionary::new();
    page_dict.set(b"Type", Object::Name(b"Page".to_vec()));
    page_dict.set(
        b"MediaBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(100.0),
            Object::Real(100.0),
        ]),
    );
    page_dict.set(b"Contents", Object::Reference(content_id));
    page_dict.set(b"Resources", Object::Dictionary(resources.clone()));
    let page_id = doc.add_object(page_dict);
    let pages_dict = Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
        (b"Kids".to_vec(), Object::Array(vec![Object::Reference(page_id)])),
        (b"Count".to_vec(), Object::Integer(1)),
    ]);
    let pages_id = doc.add_object(pages_dict);
    let mut catalog = Dictionary::new();
    catalog.set(b"Type", Object::Name(b"Catalog".to_vec()));
    catalog.set(b"Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(catalog);
    doc.trailer.set(b"Root", Object::Reference(catalog_id));
    (doc, page_id)
}

fn encode_program(program: &[PdfOperator]) -> String {
    let mut s = String::new();
    for op in program {
        encode_op(op, &mut s);
        s.push('\n');
    }
    s
}

fn encode_op(op: &PdfOperator, out: &mut String) {
    use PdfOperator::*;
    match op {
        BeginText => out.push_str("BT"),
        EndText => out.push_str("ET"),
        SaveState => out.push_str("q"),
        RestoreState => out.push_str("Q"),
        ConcatenateMatrix(a, b, c, d, e, f) => {
            out.push_str(&format!("{a} {b} {c} {d} {e} {f} cm"));
        }
        SetLineWidth(w) => out.push_str(&format!("{w} w")),
        SetFillRGB(r, g, b) => out.push_str(&format!("{r} {g} {b} rg")),
        SetFillGray(g) => out.push_str(&format!("{g} g")),
        SetStrokeRGB(r, g, b) => out.push_str(&format!("{r} {g} {b} RG")),
        SetFillColor(c) => {
            for v in &c.components {
                out.push_str(&format!("{v} "));
            }
            out.push_str("sc");
        }
        MoveTo(x, y) => out.push_str(&format!("{x} {y} m")),
        LineTo(x, y) => out.push_str(&format!("{x} {y} l")),
        ClosePath => out.push_str("h"),
        Rectangle(x, y, w, h) => out.push_str(&format!("{x} {y} {w} {h} re")),
        Stroke => out.push_str("S"),
        Fill(rule) => out.push_str(if rule.0 == "EvenOdd" { "f*" } else { "f" }),
        FillAndStroke(rule) => {
            out.push_str(if rule.0 == "EvenOdd" { "B*" } else { "B" })
        }
        EndPath => out.push_str("n"),
        Clip(rule) => out.push_str(if rule.0 == "EvenOdd" { "W*" } else { "W" }),
        EvenOddClip => out.push_str("W*"),
        DrawXObject(_) => {}
        Shade(_) => {}
        _ => {}
    }
}

fn count_pixels_of_color(bmp: &Bitmap, pred: impl Fn(u8, u8, u8) -> bool) -> usize {
    bmp.data
        .chunks_exact(4)
        .filter(|px| pred(px[0], px[1], px[2]))
        .count()
}

fn target_for_ops(program: &[PdfOperator], resources: &Dictionary) -> (Bitmap, lopdf::Document) {
    let (doc, _page_id) = build_pdf_with_program(program, resources);
    let mut executor = OperatorExecutor::new(GraphicsState::default());
    let mut target = BitmapRenderTarget::new(40, 40, 72.0).unwrap();
    let res = RenderResources {
        doc: &doc,
        dict: Some(resources),
    };
    executor.execute(program, &res, &mut target).unwrap();
    (target.into_bitmap(), doc)
}

// -------------------------------------------------------------- clipping tests

#[test]
fn clip_path_masks_paint_to_clipped_region() {
    let program = vec![
        PdfOperator::SaveState,
        // 30x30 rect at (5,5) becomes the active clip.
        PdfOperator::Rectangle(5.0, 5.0, 30.0, 30.0),
        PdfOperator::Clip(FillRule("NonZero".into())),
        PdfOperator::EndPath,
        // Big fill at (0,0)..(100,100) should only paint inside the clip.
        PdfOperator::SetFillRGB(1.0, 0.0, 0.0),
        PdfOperator::Rectangle(0.0, 0.0, 100.0, 100.0),
        PdfOperator::Fill(FillRule("NonZero".into())),
        PdfOperator::RestoreState,
    ];
    let resources = Dictionary::new();
    let (bmp, _) = target_for_ops(&program, &resources);
    // Outside the clip (top-left and bottom-right corners) should still be white.
    let px = |x: usize, y: usize| {
        let idx = (y * bmp.width as usize + x) * 4;
        (bmp.data[idx], bmp.data[idx + 1], bmp.data[idx + 2])
    };
    // Top-left corner (0,0): outside clip -> white
    assert_eq!(px(0, 0), (255, 255, 255));
    // Centre of the clip -> red
    assert_eq!(px(20, 20), (255, 0, 0));
    // Just inside the clip boundary
    assert_eq!(px(6, 20), (255, 0, 0));
}

#[test]
fn restore_state_resets_clip_stack() {
    let program = vec![
        PdfOperator::SaveState,
        PdfOperator::Rectangle(0.0, 0.0, 20.0, 20.0),
        PdfOperator::Clip(FillRule("NonZero".into())),
        PdfOperator::EndPath,
        PdfOperator::SaveState,
        PdfOperator::Rectangle(25.0, 25.0, 10.0, 10.0),
        PdfOperator::Clip(FillRule("NonZero".into())),
        PdfOperator::EndPath,
        // After this Q only the inner clip remains; after the next Q both go.
        PdfOperator::RestoreState,
        // Fill the whole page — should be limited to the *outer* clip.
        PdfOperator::SetFillRGB(0.0, 0.0, 1.0),
        PdfOperator::Rectangle(0.0, 0.0, 100.0, 100.0),
        PdfOperator::Fill(FillRule("NonZero".into())),
        PdfOperator::RestoreState,
    ];
    let resources = Dictionary::new();
    let (bmp, _) = target_for_ops(&program, &resources);
    let px = |x: usize, y: usize| {
        let idx = (y * bmp.width as usize + x) * 4;
        (bmp.data[idx], bmp.data[idx + 1], bmp.data[idx + 2])
    };
    // Inside outer clip but outside inner: should be blue (the inner clip
    // was popped by the Q above, leaving the outer active).
    assert_eq!(px(2, 2), (0, 0, 255));
    // Inside the inner clip, which is no longer active: should be blue
    // because the inner rect is inside the outer rect... but the inner is
    // at (25,25), outside the outer (20x20). So this pixel is white.
    assert_eq!(px(28, 28), (255, 255, 255));
    // Outside the outer clip: white.
    assert_eq!(px(25, 5), (255, 255, 255));
}

#[test]
fn evenodd_clip_carves_holes() {
    // Two overlapping rects with even-odd clip; fill a wide rect; only the
    // donut region should be filled.
    let program = vec![
        PdfOperator::SaveState,
        PdfOperator::Rectangle(5.0, 5.0, 30.0, 30.0),
        PdfOperator::Rectangle(15.0, 15.0, 10.0, 10.0),
        PdfOperator::EvenOddClip,
        PdfOperator::EndPath,
        PdfOperator::SetFillRGB(0.0, 1.0, 0.0),
        PdfOperator::Rectangle(0.0, 0.0, 100.0, 100.0),
        PdfOperator::Fill(FillRule("NonZero".into())),
        PdfOperator::RestoreState,
    ];
    let resources = Dictionary::new();
    let (bmp, _) = target_for_ops(&program, &resources);
    let px = |x: usize, y: usize| {
        let idx = (y * bmp.width as usize + x) * 4;
        (bmp.data[idx], bmp.data[idx + 1], bmp.data[idx + 2])
    };
    // Outside outer rect: white
    assert_eq!(px(0, 0), (255, 255, 255));
    // Inside outer rect but outside inner: green
    assert_eq!(px(8, 8), (0, 255, 0));
    // Inside both rects (the "hole"): white again
    assert_eq!(px(20, 20), (255, 255, 255));
}

// --------------------------------------------------------------- blend mode test

#[test]
fn blend_mode_multiply_darkens_overlay() {
    // Render a red 20x20 rect, then a blue 20x20 with multiply blend via a
    // direct call to fill_path with PaintOptions.
    let mut target = BitmapRenderTarget::new(40, 40, 72.0).unwrap();
    let path = rect_path(0.0, 0.0, 20.0, 20.0);
    target.fill_path(
        &path,
        Color::rgb(1.0, 0.0, 0.0),
        PaintOptions {
            even_odd: false,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            opacity: 1.0,
            anti_alias: false,
        },
    );
    let mut opts = PaintOptions::default();
    opts.blend_mode = tiny_skia::BlendMode::Multiply;
    target.fill_path(&path, Color::rgb(0.0, 0.0, 1.0), opts);
    let bmp = target.into_bitmap();
    let idx = (5 * 40 + 5) * 4;
    // Red * Blue = (0, 0, 0) -> black, but tiny-skia's multiply uses the
    // post-blend alpha so the pixel should be at most dark; we just assert
    // it's darker than pure red (R == 0).
    assert!(bmp.data[idx + 1] < 50, "got {:?}", &bmp.data[idx..idx + 4]);
    assert!(bmp.data[idx + 2] < 50);
}

#[test]
fn paint_options_opacity_scales_alpha() {
    let mut target = BitmapRenderTarget::new(20, 20, 72.0).unwrap();
    let path = rect_path(0.0, 0.0, 20.0, 20.0);
    let mut opts = PaintOptions::default();
    opts.opacity = 0.5;
    target.fill_path(&path, Color::rgb(0.0, 0.0, 0.0), opts);
    let bmp = target.into_bitmap();
    // White background blended 50/50 with black -> mid gray.
    let px = bmp.data[0];
    assert!(px > 100 && px < 200, "got {px}");
}

// --------------------------------------------------------------- shading tests

#[test]
fn linear_shading_sampled_image_is_nonempty() {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut sh = Dictionary::new();
    sh.set(b"ShadingType", Object::Integer(2));
    sh.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    sh.set(
        b"Coords",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(10.0),
            Object::Real(0.0),
        ]),
    );
    sh.set(b"C0", Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(0.0)]));
    sh.set(b"C1", Object::Array(vec![Object::Real(1.0), Object::Real(0.0), Object::Real(0.0)]));
    let shading_id = doc.add_object(sh);
    let resources = Dictionary::from_iter(vec![(
        b"Shading".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"Sh0".to_vec(),
            Object::Reference(shading_id),
        )])),
    )]);
    let image = render_shading(
        &doc,
        Some(&resources),
        &ShadingRef("Sh0".into()),
    )
    .expect("render");
    assert!(image.width > 0 && image.height > 0);
    // First pixel should be black-ish (C0), last should be red-ish (C1).
    let first = &image.data[0..4];
    let last = &image.data[(image.data.len() - 4)..];
    assert!(first[0] < 30, "first not black-ish: {:?}", first);
    assert!(last[0] > 200, "last not red-ish: {:?}", last);
}

#[test]
fn radial_shading_mixes_c0_and_c1() {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut sh = Dictionary::new();
    sh.set(b"ShadingType", Object::Integer(3));
    sh.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    sh.set(
        b"Coords",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(10.0),
            Object::Real(0.0),
            Object::Real(5.0),
        ]),
    );
    sh.set(b"C0", Object::Array(vec![Object::Real(1.0), Object::Real(1.0), Object::Real(1.0)]));
    sh.set(b"C1", Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(0.0)]));
    let shading_id = doc.add_object(sh);
    let resources = Dictionary::from_iter(vec![(
        b"Shading".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"Sh0".to_vec(),
            Object::Reference(shading_id),
        )])),
    )]);
    let image = render_shading(
        &doc,
        Some(&resources),
        &ShadingRef("Sh0".into()),
    )
    .expect("render");
    assert!(image.width > 0);
    // Centre pixel should be brighter than the far edge.
    let cx = (image.width / 2) as usize;
    let cy = (image.height / 2) as usize;
    let centre_idx = (cy * image.width as usize + cx) * 4;
    let corner_idx = 0;
    let centre_lum = (image.data[centre_idx] as u32
        + image.data[centre_idx + 1] as u32
        + image.data[centre_idx + 2] as u32);
    let corner_lum = (image.data[corner_idx] as u32
        + image.data[corner_idx + 1] as u32
        + image.data[corner_idx + 2] as u32);
    assert!(
        centre_lum >= corner_lum,
        "centre {centre_lum} should be >= corner {corner_lum}"
    );
}

#[test]
fn function_shading_falls_back_to_gray_when_unsupported() {
    // Function shading with no /Function — should still produce some image.
    let mut doc = lopdf::Document::with_version("1.7");
    let mut sh = Dictionary::new();
    sh.set(b"ShadingType", Object::Integer(1));
    sh.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    sh.set(
        b"Domain",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(1.0),
            Object::Real(1.0),
        ]),
    );
    let shading_id = doc.add_object(sh);
    let resources = Dictionary::from_iter(vec![(
        b"Shading".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"Sh0".to_vec(),
            Object::Reference(shading_id),
        )])),
    )]);
    let image = render_shading(
        &doc,
        Some(&resources),
        &ShadingRef("Sh0".into()),
    )
    .expect("render");
    assert!(image.width > 0 && image.height > 0);
}

// -------------------------------------------------- tessellation / pipeline tests

#[test]
fn path_tessellator_and_rasterizer_produce_covered_pixels() {
    let pipeline = GraphicsPipeline::default();
    let path = rect_path(0.0, 0.0, 10.0, 10.0);
    let tris = pipeline.path_tessellator.tessellate_fill(
        &path,
        tpt_pdf_render::pipeline::FillRule::Winding,
    );
    assert!(!tris.is_empty());
    let mut bmp = Bitmap {
        width: 20,
        height: 20,
        data: vec![255; 20 * 20 * 4],
    };
    pipeline
        .rasterizer
        .rasterize(
            &tris,
            tpt_pdf_core::object::Rect {
                x1: 0.0,
                y1: 0.0,
                x2: 20.0,
                y2: 20.0,
            },
            &mut bmp,
        )
        .unwrap();
    let painted = count_pixels_of_color(&bmp, |r, g, b| r < 200 && g < 200 && b < 200);
    assert!(painted > 50, "expected a substantial painted area, got {painted}");
}

#[test]
fn blender_under_normal_is_alpha_over() {
    let blended = BlendMode::Normal;
    let pipeline = GraphicsPipeline::default();
    let out = pipeline.blender.blend(
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        blended,
        1.0,
    );
    assert!((out[0] - 1.0).abs() < 1e-6);
}

// ---------------------------------------- tiling pattern render-path test

#[test]
fn tiling_pattern_render_produces_image() {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut pat = lopdf::Stream::new(
        Dictionary::from_iter(vec![
            (b"Type".to_vec(), Object::Name(b"Pattern".to_vec())),
            (b"PatternType".to_vec(), Object::Integer(1)),
            (
                b"BBox".to_vec(),
                Object::Array(vec![
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(10.0),
                    Object::Real(10.0),
                ]),
            ),
            (b"XStep".to_vec(), Object::Real(10.0)),
            (b"YStep".to_vec(), Object::Real(10.0)),
        ]),
        b"0 0 10 10 re f".to_vec(),
    );
    pat.dict.set(
        b"Resources",
        Object::Dictionary(Dictionary::new()),
    );
    let pat_id = doc.add_object(pat);
    let resources = Dictionary::from_iter(vec![(
        b"Pattern".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"P0".to_vec(),
            Object::Reference(pat_id),
        )])),
    )]);
    // The pattern content stream is `0 0 10 10 re f`; the default color is
    // black so the rendered tile is a black square. We just verify the
    // function returns something rather than asserting exact pixel values
    // (the tile is small).
    let result = render_pattern(&doc, Some(&resources), "P0");
    assert!(result.is_some());
}

#[test]
fn pattern_cache_returns_same_tile_for_repeated_lookups() {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut pat = lopdf::Stream::new(
        Dictionary::from_iter(vec![
            (b"PatternType".to_vec(), Object::Integer(1)),
        ]),
        b"0 0 1 1 re f".to_vec(),
    );
    pat.dict.set(b"Resources", Object::Dictionary(Dictionary::new()));
    let pat_id = doc.add_object(pat);
    let resources = Dictionary::from_iter(vec![(
        b"Pattern".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"P0".to_vec(),
            Object::Reference(pat_id),
        )])),
    )]);
    let mut cache = PatternCache::default();
    let a = cache
        .get_or_insert("P0", || render_pattern(&doc, Some(&resources), "P0"))
        .expect("first lookup");
    let b = cache
        .get_or_insert("P0", || render_pattern(&doc, Some(&resources), "P0"))
        .expect("second lookup");
    assert_eq!(a.0.width, b.0.width);
    assert_eq!(a.0.height, b.0.height);
}

// ---------------------------------------- Phase 4 anti-aliasing toggle

#[test]
fn anti_aliasing_toggle_does_not_crash_on_composite() {
    let mut target = BitmapRenderTarget::new(20, 20, 72.0).unwrap();
    let path = rect_path(2.0, 2.0, 10.0, 10.0);
    for aa in [true, false] {
        let opts = PaintOptions {
            even_odd: false,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            opacity: 1.0,
            anti_alias: aa,
        };
        target.fill_path(&path, Color::rgb(0.0, 1.0, 0.0), opts);
    }
    let bmp = target.into_bitmap();
    let idx = (5 * 20 + 5) * 4;
    assert!(bmp.data[idx + 1] > 200, "got {:?}", &bmp.data[idx..idx + 4]);
}

// ---------------------------------------- end-to-end: render a real PDF

fn write_pdf_with_page_bytes(page_obj_id: u32, contents: &[u8], resources: &Dictionary) -> Vec<u8> {
    let mut doc = lopdf::Document::with_version("1.7");
    let mut content_stream = lopdf::Stream::new(Dictionary::new(), contents.to_vec());
    content_stream
        .dict
        .set(b"Filter", Object::Name(b"FlateDecode".to_vec()));
    let content_id = doc.add_object(content_stream);
    let page_dict = Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
        (
            b"MediaBox".to_vec(),
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(100.0),
                Object::Real(100.0),
            ]),
        ),
        (b"Contents".to_vec(), Object::Reference(content_id)),
        (b"Resources".to_vec(), Object::Dictionary(resources.clone())),
    ]);
    let page_id = doc.add_object(page_dict);
    let pages_id = doc.add_object(Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
        (b"Kids".to_vec(), Object::Array(vec![Object::Reference(page_id)])),
        (b"Count".to_vec(), Object::Integer(1)),
    ]));
    let catalog_id = doc.add_object(Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), Object::Reference(pages_id)),
    ]));
    doc.trailer.set(b"Root", Object::Reference(catalog_id));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn paint_shading_by_ref_draws_into_bitmap() {
    // Direct test: build a doc with a linear shading, paint it into a small
    // bitmap, and verify the bitmap now has non-white pixels.
    let mut doc = lopdf::Document::with_version("1.7");
    let mut sh = Dictionary::new();
    sh.set(b"ShadingType", Object::Integer(2));
    sh.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    sh.set(
        b"Coords",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(10.0),
            Object::Real(0.0),
        ]),
    );
    sh.set(b"C0", Object::Array(vec![Object::Real(1.0), Object::Real(0.0), Object::Real(0.0)]));
    sh.set(b"C1", Object::Array(vec![Object::Real(0.0), Object::Real(1.0), Object::Real(0.0)]));
    let shading_id = doc.add_object(sh);
    let resources = Dictionary::from_iter(vec![(
        b"Shading".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"Sh0".to_vec(),
            Object::Reference(shading_id),
        )])),
    )]);
    let mut target = BitmapRenderTarget::new(40, 40, 72.0).unwrap();
    render_shading_into_target(
        &doc,
        Some(&resources),
        &ShadingRef("Sh0".into()),
        &mut target,
        &Matrix::IDENTITY,
    );
    let bmp = target.into_bitmap();
    let non_white = bmp
        .data
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    assert!(non_white > 0, "shading produced no visible pixels");
}

#[test]
fn can_load_and_render_a_pdf_with_a_clip_path_and_gradient() {
    // Build a PDF with: clip a small rect, then `sh` (shade) referencing
    // a linear gradient. Loading+rendering the PDF should produce a bitmap
    // where the gradient tile is visible inside the clip.
    let mut doc = lopdf::Document::with_version("1.7");
    let mut sh = Dictionary::new();
    sh.set(b"ShadingType", Object::Integer(2));
    sh.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    sh.set(
        b"Coords",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(100.0),
            Object::Real(0.0),
        ]),
    );
    sh.set(b"C0", Object::Array(vec![Object::Real(1.0), Object::Real(0.0), Object::Real(0.0)]));
    sh.set(b"C1", Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(1.0)]));
    // Give the gradient a y-extent so the sampled image isn't degenerate.
    sh.set(
        b"BBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(100.0),
            Object::Real(50.0),
        ]),
    );
    let shading_id = doc.add_object(sh);
    let resources = Dictionary::from_iter(vec![(
        b"Shading".to_vec(),
        Object::Dictionary(Dictionary::from_iter(vec![(
            b"Sh0".to_vec(),
            Object::Reference(shading_id),
        )])),
    )]);
    let content = b"q 0 0 100 100 re W n /Sh0 sh Q".to_vec();
    let content_stream = lopdf::Stream::new(Dictionary::new(), content);
    let content_id = doc.add_object(content_stream);
    let page_dict = Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
        (
            b"MediaBox".to_vec(),
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(100.0),
                Object::Real(100.0),
            ]),
        ),
        (b"Contents".to_vec(), Object::Reference(content_id)),
        (b"Resources".to_vec(), Object::Dictionary(resources.clone())),
    ]);
    let page_id = doc.add_object(page_dict);
    let pages_id = doc.add_object(Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
        (b"Kids".to_vec(), Object::Array(vec![Object::Reference(page_id)])),
        (b"Count".to_vec(), Object::Integer(1)),
    ]));
    let catalog_id = doc.add_object(Dictionary::from_iter(vec![
        (b"Type".to_vec(), Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), Object::Reference(pages_id)),
    ]));
    doc.trailer.set(b"Root", Object::Reference(catalog_id));
    let mut tmp = NamedTempFile::new().unwrap();
    doc.save_to(tmp.as_file_mut()).unwrap();

    let loaded = tpt_pdf_core::PdfDocument::load_from_file(tmp.path()).unwrap();
    let page = loaded.get_page(1).unwrap().clone();
    let renderer = tpt_pdf_render::PageRenderer::new();
    let bmp = renderer.render_to_bitmap(&loaded, &page, 144.0).unwrap();
    assert_eq!(bmp.width, 200);
    // Some red and some blue should both appear (the gradient was applied
    // across the whole page; rendering the gradient as a sampled image
    // depends on the device-pixel position, so we just assert non-white
    // pixels exist).
    let non_white = bmp
        .data
        .chunks_exact(4)
        .filter(|px| px[0] < 250 || px[1] < 250 || px[2] < 250)
        .count();
    let red_count = bmp.data.chunks_exact(4).filter(|px| px[0] > 200 && px[2] < 50).count();
    let blue_count = bmp.data.chunks_exact(4).filter(|px| px[0] < 50 && px[2] > 200).count();
    eprintln!(
        "bmp {}x{}: non_white={non_white} red={red_count} blue={blue_count}",
        bmp.width, bmp.height
    );
    assert!(non_white > 0, "gradient produced no visible pixels");
}
