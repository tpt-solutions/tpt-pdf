//! Phase 6 colour-and-image regression tests.
//!
//! Verifies:
//!   * `Color::from_components` resolves every supported colour space to a
//!     sensible RGBA (no `Color::BLACK` fallthrough for valid inputs).
//!   * CMYK → RGB matches the naive spec inversion.
//!   * CIE Lab → sRGB round-trips a neutral gray through the D50 PCS /
//!     Bradford chromatic adaptation.
//!   * Calibrated RGB → sRGB matches the default sRGB primaries when given
//!     identity parameters.
//!   * `IccProfile::parse` accepts a canonical sRGB header and rejects
//!     malformed inputs.
//!   * `ImageDecoder` decodes raw grayscale/RGB sample buffers into the
//!     8-bit RGBA representation the rasteriser consumes.
//!   * `TintFunction::evaluate` reproduces linear, exponential, and
//!     sampled-table transforms for spot-colour tints.

use tpt_pdf_render::color::{
    bradford_d65_to_d50, cal_rgb_to_xyz, lab_to_xyz_d50, srgb_gamma, srgb_inverse_gamma,
    srgb_to_xyz_d65, xyz_d50_to_lab, xyz_d50_to_srgb, xyz_to_srgb, Color, ColorSpace, IccProfile,
    TintFunction,
};
use tpt_pdf_render::{ImageDecoder, ImageFormat, ImageParams};

#[test]
fn cmyk_to_rgb_matches_simple_inversion() {
    let c = Color::from_components(&[0.0, 1.0, 1.0, 0.0], Some(ColorSpace::DeviceCMYK));
    // C=0, M=1, Y=1, K=0 → R=1, G=0, B=0 (pure red, minus magenta+yellow = red)
    assert!((c.r - 1.0).abs() < 1e-4, "expected red, got {:?}", c);
    assert!(c.g.abs() < 1e-4);
    assert!(c.b.abs() < 1e-4);
}

#[test]
fn device_gray_and_rgb_resolve_via_components() {
    let g = Color::from_components(&[0.5], Some(ColorSpace::DeviceGray));
    assert!((g.r - 0.5).abs() < 1e-4);
    assert!((g.g - 0.5).abs() < 1e-4);

    let rgb = Color::from_components(&[0.1, 0.2, 0.3], Some(ColorSpace::DeviceRGB));
    assert!((rgb.r - 0.1).abs() < 1e-4);
    assert!((rgb.g - 0.2).abs() < 1e-4);
    assert!((rgb.b - 0.3).abs() < 1e-4);
}

#[test]
fn lab_neutral_maps_to_neutral_srgb() {
    // CIE Lab L=50, a=0, b=0 → a mid-gray (D50 reference).
    let xyz = lab_to_xyz_d50(50.0, 0.0, 0.0);
    let (r, g, b) = xyz_d50_to_srgb(xyz);
    assert!(
        (r as i32 - g as i32).abs() < 10,
        "R/G should be near-equal for neutral Lab, got {} {} {}",
        r,
        g,
        b
    );
    assert!(
        (g as i32 - b as i32).abs() < 10,
        "G/B should be near-equal for neutral Lab, got {} {} {}",
        r,
        g,
        b
    );
}

#[test]
fn lab_to_srgb_extremes_are_in_unit_range() {
    // White in Lab → near (255,255,255) after D50→D65 adaptation.
    let (r, g, b) = xyz_d50_to_srgb(lab_to_xyz_d50(100.0, 0.0, 0.0));
    assert!(
        r >= 240 && g >= 240 && b >= 240,
        "white Lab should be bright, got {} {} {}",
        r,
        g,
        b
    );
    // Black in Lab → near (0,0,0).
    let (r, g, b) = xyz_d50_to_srgb(lab_to_xyz_d50(0.0, 0.0, 0.0));
    assert!(
        r < 16 && g < 16 && b < 16,
        "black Lab should be dark, got {} {} {}",
        r,
        g,
        b
    );
}

#[test]
fn xyz_d50_lab_round_trip_is_stable() {
    // Identity of xyz_d50_to_lab ∘ lab_to_xyz_d50 within rounding tolerance.
    let start = [0.4, 0.5, 0.6];
    let (l, a, b) = xyz_d50_to_lab(start);
    let back = lab_to_xyz_d50(l, a, b);
    for (a, b) in start.iter().zip(back.iter()) {
        assert!((a - b).abs() < 1e-3, "{} vs {}", a, b);
    }
}

#[test]
fn bradford_adaptation_keeps_white_under_white() {
    // The Bradford-derived matrix should map D65 white close to D50 white.
    let w = bradford_d65_to_d50([0.9505, 1.0000, 1.0890]);
    assert!((w[0] - 0.9642).abs() < 1e-3, "got {:?}", w);
    assert!((w[1] - 1.0000).abs() < 1e-3);
    assert!((w[2] - 0.8249).abs() < 1e-3);
}

#[test]
fn cal_rgb_to_xyz_default_matrix_matches_srgb() {
    let xyz = cal_rgb_to_xyz(1.0, 0.0, 0.0).expect("cal_rgb should resolve");
    let expected = srgb_to_xyz_d65(1.0, 0.0, 0.0);
    for (a, b) in xyz.iter().zip(expected.iter()) {
        assert!((a - b).abs() < 1e-3, "{} vs {}", a, b);
    }
}

#[test]
fn srgb_companding_round_trips_in_unit_range() {
    for v in [0.0f64, 0.001, 0.1, 0.5, 1.0] {
        let linear = srgb_gamma(v);
        let back = srgb_inverse_gamma(linear);
        assert!((back - v).abs() < 1e-6, "{} -> {} -> {}", v, linear, back);
    }
}

#[test]
fn separation_and_device_n_default_to_linear_gray() {
    // The fallback (no tint function provided) returns a linear gray
    // ramp from black at t=1.0 to white at t=0.0; this matches what most
    // lenient renderers do when they can't evaluate the spec-defined
    // tint transform.
    let c = Color::from_components(&[0.25], Some(ColorSpace::Separation));
    assert!((c.r - 0.75).abs() < 1e-4, "Separation fallback: {:?}", c);

    // DeviceN with 4 components maps through CMYK in this fallback path.
    let c = Color::from_components(&[0.0, 1.0, 1.0, 0.0], Some(ColorSpace::DeviceN));
    assert!((c.r - 1.0).abs() < 1e-4);
}

/// Build a minimal but valid 128-byte ICC header followed by an empty
/// tag table. The result passes header validation but has no tags.
fn minimal_icc_header() -> Vec<u8> {
    let mut buf = vec![0u8; 132];
    let size: u32 = buf.len() as u32;
    buf[0..4].copy_from_slice(&size.to_be_bytes());
    buf[4..8].copy_from_slice(&[0, 0, 0, 0]);
    // Version 4.1.0.0
    buf[8..12].copy_from_slice(&[0x04, 0x10, 0x00, 0x00]);
    buf[12..16].copy_from_slice(b"mntr");
    buf[16..20].copy_from_slice(b"RGB ");
    buf[20..24].copy_from_slice(b"XYZ ");
    buf[64..68].copy_from_slice(&1u32.to_be_bytes());
    buf[36..40].copy_from_slice(b"acsp");
    buf[128..132].copy_from_slice(&0u32.to_be_bytes());
    buf
}

#[test]
fn icc_parse_accepts_minimal_header() {
    let data = minimal_icc_header();
    let profile = IccProfile::parse(&data).expect("minimal header should parse");
    assert_eq!(profile.size as usize, data.len());
    assert_eq!(profile.version_major, 4);
    assert_eq!(profile.version_minor, 1);
    assert_eq!(profile.color_space as i32, 1, "RGB expected");
    assert_eq!(profile.device_class, *b"mntr");
}

#[test]
fn icc_parse_rejects_bad_magic() {
    let mut data = minimal_icc_header();
    data[36..40].copy_from_slice(b"XXXX");
    assert!(IccProfile::parse(&data).is_err());
}

#[test]
fn icc_parse_rejects_truncated_buffer() {
    let data = vec![0u8; 10];
    assert!(IccProfile::parse(&data).is_err());
}

#[test]
fn tint_function_constant_returns_constant() {
    let f = TintFunction::Constant(vec![0.5, 0.25, 0.75]);
    assert_eq!(f.evaluate(0.0), vec![0.5, 0.25, 0.75]);
    assert_eq!(f.evaluate(1.0), vec![0.5, 0.25, 0.75]);
}

#[test]
fn tint_function_exponential_is_linear_at_n1() {
    let f = TintFunction::Exponential {
        c0: vec![0.0],
        c1: vec![1.0],
        n: 1.0,
    };
    assert!((f.evaluate(0.5)[0] - 0.5).abs() < 1e-6);
    assert!((f.evaluate(0.0)[0]).abs() < 1e-6);
    assert!((f.evaluate(1.0)[0] - 1.0).abs() < 1e-6);
}

#[test]
fn tint_function_exponential_with_squaring() {
    let f = TintFunction::Exponential {
        c0: vec![0.0],
        c1: vec![1.0],
        n: 2.0,
    };
    assert!((f.evaluate(0.5)[0] - 0.25).abs() < 1e-6);
}

#[test]
fn tint_function_sampled_returns_table_value() {
    let f = TintFunction::Sampled {
        domains: vec![(0.0, 1.0)],
        samples: vec![0.0, 0.5, 1.0],
        n_outputs: 1,
    };
    let v = f.evaluate(1.0);
    assert_eq!(v.len(), 1);
    assert!((v[0] - 1.0).abs() < 1e-6, "v={:?}", v);
    let v = f.evaluate(0.5);
    assert!((v[0] - 0.5).abs() < 1e-6, "v={:?}", v);
    let v = f.evaluate(0.0);
    assert!((v[0]).abs() < 1e-6, "v={:?}", v);
}

#[test]
fn decodes_trivial_raw_4px_gray() {
    let decoder = ImageDecoder;
    let params = ImageParams {
        width: 2,
        height: 2,
        color_space: ColorSpace::DeviceGray,
        bits_per_component: 8,
        ..Default::default()
    };
    let img = decoder
        .decode(&[10, 20, 30, 40], ImageFormat::Raw, &params)
        .expect("raw decode");
    assert_eq!(img.width, 2);
    assert_eq!(img.height, 2);
    assert_eq!(img.data, vec![10, 20, 30, 40]);
}

#[test]
fn decodes_raw_rgb_to_rgba8() {
    let decoder = ImageDecoder;
    let params = ImageParams {
        width: 1,
        height: 1,
        color_space: ColorSpace::DeviceRGB,
        bits_per_component: 8,
        ..Default::default()
    };
    let img = decoder
        .decode(&[255, 128, 64], ImageFormat::Raw, &params)
        .expect("raw rgb decode");
    let rgba = img.to_rgba8();
    assert_eq!(rgba, vec![255, 128, 64, 255]);
}

#[test]
fn decodes_raw_gray_to_rgba8() {
    let decoder = ImageDecoder;
    let params = ImageParams {
        width: 1,
        height: 1,
        color_space: ColorSpace::DeviceGray,
        bits_per_component: 8,
        ..Default::default()
    };
    let img = decoder
        .decode(&[200], ImageFormat::Raw, &params)
        .expect("raw gray decode");
    let rgba = img.to_rgba8();
    assert_eq!(rgba, vec![200, 200, 200, 255]);
}

#[test]
fn ccitt_decode_rejects_zero_dimensions() {
    let decoder = ImageDecoder;
    let params = ImageParams::default();
    let err = decoder
        .decode(&[], ImageFormat::CcittFax, &params)
        .expect_err("zero dim should fail");
    let msg = format!("{:?}", err);
    assert!(
        msg.contains("CCITT") || msg.contains("width"),
        "msg: {}",
        msg
    );
}

#[test]
fn raw_decode_16bit_keeps_high_byte() {
    let decoder = ImageDecoder;
    let params = ImageParams {
        width: 2,
        height: 1,
        bits_per_component: 16,
        color_space: tpt_pdf_render::ColorSpace::DeviceGray,
        ..Default::default()
    };
    let image = decoder
        .decode(&[0x12, 0x34, 0xAB, 0xCD], ImageFormat::Raw, &params)
        .expect("16-bit raw decodes");
    assert_eq!(image.bits_per_component, 8);
    assert_eq!(image.data, vec![0x12, 0xAB]);
}

#[test]
fn raw_decode_unpacks_1_2_4_bit_samples() {
    let decoder = ImageDecoder;
    let gray = tpt_pdf_render::ColorSpace::DeviceGray;
    // 1-bit, 3 pixels wide: 1,0,1 packed MSB-first -> 255,0,255.
    let one = ImageParams {
        width: 3,
        height: 1,
        bits_per_component: 1,
        color_space: gray,
        ..Default::default()
    };
    let img = decoder
        .decode(&[0b1010_0000], ImageFormat::Raw, &one)
        .unwrap();
    assert_eq!(img.data, vec![255, 0, 255]);
    // 2-bit, 2 pixels wide: 3,1 -> 255,85.
    let two = ImageParams {
        width: 2,
        height: 1,
        bits_per_component: 2,
        color_space: gray,
        ..Default::default()
    };
    let img = decoder
        .decode(&[0b1101_0000], ImageFormat::Raw, &two)
        .unwrap();
    assert_eq!(img.data, vec![255, 85]);
    // 4-bit, 2 pixels wide: 0xF, 0x0 -> 255, 0.
    let four = ImageParams {
        width: 2,
        height: 1,
        bits_per_component: 4,
        color_space: gray,
        ..Default::default()
    };
    let img = decoder.decode(&[0xF0], ImageFormat::Raw, &four).unwrap();
    assert_eq!(img.data, vec![255, 0]);
}

#[test]
fn raw_decode_rejects_odd_bit_depth() {
    let decoder = ImageDecoder;
    let params = ImageParams {
        width: 1,
        height: 1,
        bits_per_component: 3,
        ..Default::default()
    };
    let err = decoder
        .decode(&[0], ImageFormat::Raw, &params)
        .expect_err("3-bit raw should be rejected");
    assert!(format!("{err:?}").contains("3-bit"));
}

#[test]
fn srgb_to_xyz_white_is_d65_white() {
    let xyz = srgb_to_xyz_d65(1.0, 1.0, 1.0);
    assert!((xyz[0] - 0.9505).abs() < 1e-3, "got {:?}", xyz);
    assert!((xyz[1] - 1.0).abs() < 1e-3);
    assert!((xyz[2] - 1.0890).abs() < 1e-3);
}

#[test]
fn xyz_to_srgb_round_trips_through_white() {
    let (r, g, b) = xyz_to_srgb([0.9505, 1.0, 1.0890]);
    assert!(r >= 252 && g >= 252 && b >= 252, "got {} {} {}", r, g, b);
}
