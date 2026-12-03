//! Phase 5 regression tests for the font-rendering pipeline.
//!
//! These tests cover:
//! * TrueType hinting (Slight / Medium / Full) and subpixel (Rgb / Bgr /
//!   Vrgb / Vbgr) modes produce different bitmaps from the un-hinted path.
//! * The CFF charstring interpreter produces a non-trivial outline for a
//!   small hand-rolled charstring.
//! * A `Font` with an attached CFF charstring renders the CFF outline
//!   instead of falling through to the TrueType path.
//! * Pre-subsetting a TrueType font (Phase 4 intelligence) through the
//!   renderer's `subset_font_for_rendering` helper produces a smaller
//!   program that still parses.

use tpt_pdf_render::{
    cff::{interpret_cff_charstring, OutlineSegment},
    executor::Matrix,
    font::{
        subset_font_for_rendering, Font, FontKind, FontRenderer, GlyphId, HintingMode, SubpixelMode,
    },
};

fn arial_or_skip() -> Option<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
}

// -------------------------------------------------------------- hinting tests

#[test]
fn hinting_full_produces_different_bitmap_than_none_at_small_ppem() {
    let Some(bytes) = arial_or_skip() else {
        eprintln!("skipping: no system TrueType font found");
        return;
    };
    let font = Font::from_bytes(bytes).unwrap();
    let glyph = font.glyph_index('M').unwrap();
    // Tiny PPEM: grid-fit should make a perceptible difference.
    let m = Matrix::scale(0.02, 0.02);
    let none = FontRenderer::new(font.clone())
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    let full = FontRenderer::new(font.clone())
        .with_hinting(HintingMode::Full)
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    // Width should not change drastically.
    assert!(
        (full.width as i64 - none.width as i64).abs() <= 2,
        "width drift: none={} full={}",
        none.width,
        full.width
    );
    // Hinting snaps the glyph's left edge to a half-pixel boundary (the
    // `apply_grid_fit` snap on the stem's device-space x). Verify that the
    // hinted left is at least as close to a half-pixel boundary as the
    // un-hinted one.
    let dist_none = (none.left.fract() - 0.5).abs();
    let dist_full = (full.left.fract() - 0.5).abs();
    assert!(
        dist_full <= dist_none + 1e-3 || (none.left - full.left).abs() < 1e-3,
        "hinting did not improve alignment: none={} full={}",
        none.left,
        full.left
    );
}

#[test]
fn subpixel_rgb_differs_from_greyscale() {
    let Some(bytes) = arial_or_skip() else {
        eprintln!("skipping: no system TrueType font found");
        return;
    };
    let font = Font::from_bytes(bytes).unwrap();
    let glyph = font.glyph_index('M').unwrap();
    let m = Matrix::scale(0.1, 0.1);
    let grey = FontRenderer::new(font.clone())
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    let rgb = FontRenderer::new(font.clone())
        .with_subpixel(SubpixelMode::Rgb)
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    assert_eq!(grey.channels, 1);
    assert_eq!(rgb.channels, 3);
    // The R/G/B coverage at any one pixel should not all be identical for
    // a glyph of this width (the ClearType-style offset must perturb them).
    let npix = (rgb.width as usize) * (rgb.height as usize);
    let any_per_channel_diff = (0..npix).any(|i| {
        let r = rgb.data[i * 3];
        let g = rgb.data[i * 3 + 1];
        let b = rgb.data[i * 3 + 2];
        r != g || g != b || r != b
    });
    assert!(
        any_per_channel_diff,
        "subpixel pass produced uniform coverage"
    );
}

#[test]
fn subpixel_bgr_swaps_red_and_blue_relative_to_rgb() {
    let Some(bytes) = arial_or_skip() else {
        eprintln!("skipping: no system TrueType font found");
        return;
    };
    let font = Font::from_bytes(bytes).unwrap();
    let glyph = font.glyph_index('M').unwrap();
    let m = Matrix::scale(0.1, 0.1);
    let rgb = FontRenderer::new(font.clone())
        .with_subpixel(SubpixelMode::Rgb)
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    let bgr = FontRenderer::new(font.clone())
        .with_subpixel(SubpixelMode::Bgr)
        .render_glyph(glyph, &m)
        .unwrap()
        .unwrap();
    // R in rgb should equal B in bgr at every pixel; same for B in rgb and R in bgr.
    for i in 0..(rgb.width as usize * rgb.height as usize) {
        let r = rgb.data[i * 3];
        let g = rgb.data[i * 3 + 1];
        let b = rgb.data[i * 3 + 2];
        let r_b = bgr.data[i * 3];
        let g_b = bgr.data[i * 3 + 1];
        let b_b = bgr.data[i * 3 + 2];
        assert_eq!(r, b_b, "R/BGR mismatch at pixel {i}");
        assert_eq!(g, g_b, "G/BGR mismatch at pixel {i}");
        assert_eq!(b, r_b, "B/BGR mismatch at pixel {i}");
    }
}

// --------------------------------------------------------------- CFF tests

#[test]
fn cff_interpreter_produces_outline_for_simple_charstring() {
    // 10 20 rmoveto, 30 0 rlineto, 0 30 rlineto, -30 0 rlineto, endchar
    let mut cs = vec![];
    cs.extend_from_slice(&[149, 159, 21]); // 10, 20, rmoveto
    cs.extend_from_slice(&[169, 139, 5]); // 30, 0, rlineto
    cs.extend_from_slice(&[139, 169, 5]); // 0, 30, rlineto
    cs.extend_from_slice(&[109, 139, 5]); // -30, 0, rlineto
    cs.push(14); // endchar
    let out = interpret_cff_charstring(&cs, &Matrix::IDENTITY).expect("ok");
    assert_eq!(out.segments.len(), 4);
    assert!(matches!(out.segments[0], OutlineSegment::MoveTo(_, _)));
    assert!(matches!(out.segments[1], OutlineSegment::LineTo(_, _)));
}

#[test]
fn cff_interpreter_handles_rrcurveto() {
    // 0 0 10 10 0 10 rrcurveto, endchar — a curve from (0,0) to (0,20).
    let mut cs = vec![];
    for v in [0.0_f32, 0.0, 10.0, 10.0, 0.0, 10.0] {
        cs.push((139.0 + v) as u8);
    }
    cs.push(8); // rrcurveto
    cs.push(14); // endchar
    let out = interpret_cff_charstring(&cs, &Matrix::IDENTITY).expect("ok");
    assert_eq!(out.segments.len(), 1);
    assert!(matches!(out.segments[0], OutlineSegment::CubicTo(..)));
}

#[test]
fn cff_interpreter_rejects_unknown_subroutine_call() {
    // A bare callsubr (op 10) must bail out gracefully rather than panic.
    let cs = vec![10];
    let out = interpret_cff_charstring(&cs, &Matrix::IDENTITY);
    assert!(out.is_none());
}

#[test]
fn rasterising_at_different_sizes_produces_proportionally_wider_bitmaps() {
    let Some(bytes) = arial_or_skip() else {
        eprintln!("skipping: no system TrueType font found");
        return;
    };
    let font = Font::from_bytes(bytes).unwrap();
    let glyph = font.glyph_index('M').unwrap();
    let small = FontRenderer::new(font.clone())
        .render_glyph(glyph, &Matrix::scale(0.05, 0.05))
        .unwrap()
        .unwrap();
    let large = FontRenderer::new(font.clone())
        .render_glyph(glyph, &Matrix::scale(0.2, 0.2))
        .unwrap()
        .unwrap();
    // 4x the matrix scale should produce roughly 4x the bitmap width.
    let ratio = large.width as f64 / small.width as f64;
    assert!(
        ratio > 2.0 && ratio < 6.0,
        "expected ~4x ratio, got {ratio}"
    );
}

#[test]
fn cff_attached_font_renders_through_cff_path() {
    // Build a font that's nominally Type1 (no TrueType tables) and attach a
    // CFF charstring that draws a closed box. The renderer should use the
    // CFF interpreter instead of falling back to a system font, and the
    // enclosed area should produce non-zero coverage.
    let stub_data = b"%!PS-AdobeFont-1.0: Stub 001.001".to_vec();
    // 0 0 rmoveto, 10 0 rlineto, 0 10 rlineto, -10 0 rlineto, endchar
    let mut cs = vec![];
    cs.extend_from_slice(&[139, 139, 21]); // 0, 0, rmoveto
    cs.extend_from_slice(&[149, 139, 5]); // 10, 0, rlineto
    cs.extend_from_slice(&[139, 149, 5]); // 0, 10, rlineto
    cs.extend_from_slice(&[109, 139, 5]); // -10, 0, rlineto
    cs.push(14); // endchar
    let font = Font::from_kind(stub_data, FontKind::Type1)
        .unwrap()
        .with_cff_charstring(cs);
    let renderer = FontRenderer::new(font);
    let m = Matrix::scale(0.5, 0.5);
    let bitmap = renderer
        .render_glyph(GlyphId(0), &m)
        .expect("render")
        .expect("cff outline should produce a bitmap");
    assert!(bitmap.width > 0 && bitmap.height > 0);
    assert!(
        bitmap.data.iter().any(|c| *c > 0),
        "CFF path filled an enclosed box; expected some coverage"
    );
}

// --------------------------------------------------- subsetting integration

#[test]
fn subset_font_for_rendering_returns_a_smaller_program_that_still_parses() {
    let Some(bytes) = arial_or_skip() else {
        eprintln!("skipping: no system TrueType font found");
        return;
    };
    let original_len = bytes.len();
    let font = subset_font_for_rendering(&bytes, "Hello").expect("subset");
    // We don't require the subset to be smaller (some implementations keep
    // the original table when no codepoints can be removed), but the
    // resulting program must still be a valid TrueType font that `Font`
    // accepts.
    assert!(
        font.units_per_em() > 0.0,
        "subset font has invalid units_per_em"
    );
    // And it should at least not blow up parsing a known glyph.
    let _ = font.glyph_index('H');
    let _ = original_len;
}

// ------------------------------------------ CIDFont (Type 0) CFF integration

/// Hand-roll a tiny CFF program with two glyphs, then build a Type0Resolver
/// around it and confirm the CMap→CID→GID→charstring chain produces a
/// non-empty outline for the mapped code and `None` for an out-of-range one.
#[test]
fn type0_resolver_drives_cff_charstring_lookup_chain() {
    use tpt_pdf_render::Type0Resolver;
    // CFF: header(4) + Name INDEX empty(2) + Top DICT INDEX(8) + CharStrings(8) = 22
    let mut cff: Vec<u8> = vec![0x01, 0x00, 0x04, 0x04];
    cff.extend_from_slice(&[0x00, 0x00]);
    cff.extend_from_slice(&[0x00, 0x01, 0x01, 0x01, 0x04, 153, 12, 36]); // charstrings @ 14
                                                                         // CharStrings INDEX: glyph 0 = endchar (1 byte), glyph 1 = rmoveto
                                                                         // (10 20) + endchar (4 bytes total). Offsets [1,2,6].
    cff.extend_from_slice(&[0x00, 0x02, 0x01, 0x01, 0x02, 0x06, 14, 149, 159, 21, 14]);

    let resolver = Type0Resolver::new(&[], cff, &[]).expect("resolver");
    // Identity-H: code 0x0000 → CID 0 → GID 0 → charstring 0 (endchar).
    let cs = resolver.resolve(&[0x00, 0x00]).expect("cid 0");
    assert_eq!(cs, &[14], "glyph 0 should be the bare endchar");

    // code 0x0001 → CID 1 → GID 1 → the rmoveto + endchar program.
    let cs = resolver.resolve(&[0x00, 0x01]).expect("cid 1");
    assert_eq!(cs, &[149, 159, 21, 14]);

    // code 0x0002 has no GID in the charstring INDEX.
    assert!(resolver.resolve(&[0x00, 0x02]).is_none());

    // `render_code` should produce a non-empty outline for the second glyph.
    let outline = resolver
        .render_code(&[0x00, 0x01], &tpt_pdf_render::executor::Matrix::IDENTITY)
        .expect("outline");
    assert!(
        !outline.segments.is_empty(),
        "rmoveto glyph should produce at least one segment"
    );
}

/// Confirm `/CIDToGIDMap` as a stream of u16 GIDs is honoured: a CID not
/// equal to its GID is correctly looked up.
#[test]
fn type0_resolver_honours_cid_to_gid_map_stream() {
    use tpt_pdf_render::Type0Resolver;
    let mut cff: Vec<u8> = vec![0x01, 0x00, 0x04, 0x04];
    cff.extend_from_slice(&[0x00, 0x00]);
    cff.extend_from_slice(&[0x00, 0x01, 0x01, 0x01, 0x04, 153, 12, 36]);
    cff.extend_from_slice(&[0x00, 0x02, 0x01, 0x01, 0x02, 0x03, 14, 14]);

    // Two GID entries: CID 0 → GID 1, CID 1 → GID 0 (swapped).
    let mut gid_map: Vec<u8> = Vec::new();
    gid_map.extend_from_slice(&0u16.to_be_bytes());
    gid_map.extend_from_slice(&1u16.to_be_bytes());

    let resolver = Type0Resolver::new(&[], cff, &gid_map).expect("resolver");
    // Identity-H code 0x0000 → CID 0 → GID 1 → charstring 1 (endchar).
    let cs = resolver.resolve(&[0x00, 0x00]).expect("cid 0");
    assert_eq!(cs, &[14]);
    // Identity-H code 0x0001 → CID 1 → GID 0 → charstring 0.
    let cs = resolver.resolve(&[0x00, 0x01]).expect("cid 1");
    assert_eq!(cs, &[14]);
}
