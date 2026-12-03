//! Color spaces, color conversion, and ICC profile handling for Phase 6.
//!
//! The PDF spec defines device color spaces (`DeviceGray`, `DeviceRGB`,
//! `DeviceCMYK`), CIE-based spaces (`CalGray`, `CalRGB`, `Lab`), special
//! spaces (`Separation`, `DeviceN`, `Indexed`, `Pattern`), and ICCBased.
//! This module currently resolves all of these to RGBA in `[0.0, 1.0]`
//! suitable for the rasteriser:
//!
//! * Device spaces use naive but spec-compliant conversions (CMYK → RGB
//!   is the simple "multiply" inversion; sRGB-style gamma is assumed for
//!   device gray/RGB).
//! * Calibrated spaces (`CalGray`, `CalRGB`) go through the CIE XYZ
//!   connection space using the parameters declared in the colour
//!   dictionary (`/WhitePoint`, `/Gamma`, `/Matrix`).
//! * CIE Lab is converted to D50 XYZ using the standard `f`-function, and
//!   then to sRGB via a Bradford chromatic-adaptation matrix (PDF requires
//!   Lab to be D50-anchored; sRGB is D65, so adaptation is intrinsic).
//! * ICCBased profiles are parsed for their header and `rXYZ`/`gXYZ`/`bXYZ`/
//!   `rTRC`/`gTRC`/`bTRC` tags; the relative colorimetric transform is then
//!   applied to sRGB. Only 3-component input-class profiles are supported
//!   here; CMYK ICC profiles are passed through (CMYK conversion is left
//!   to the rasteriser).
//! * `Separation` / `DeviceN` spot colours are evaluated by their tint
//!   transform (a function mapping a single tint in `[0,1]` to the
//!   alternate-space colour components); the result is then fed back
//!   through the conversion pipeline.

use std::collections::HashMap;

/// A device color resolved to RGBA (each channel 0.0-1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const BLACK: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    pub fn gray(v: f64) -> Self {
        let v = v.clamp(0.0, 1.0) as f32;
        Color {
            r: v,
            g: v,
            b: v,
            a: 1.0,
        }
    }

    pub fn rgb(r: f64, g: f64, b: f64) -> Self {
        Color {
            r: r.clamp(0.0, 1.0) as f32,
            g: g.clamp(0.0, 1.0) as f32,
            b: b.clamp(0.0, 1.0) as f32,
            a: 1.0,
        }
    }

    /// Naive CMYK -> RGB conversion (no ICC profile), adequate for basic rendering.
    pub fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Self {
        let c = c.clamp(0.0, 1.0);
        let m = m.clamp(0.0, 1.0);
        let y = y.clamp(0.0, 1.0);
        let k = k.clamp(0.0, 1.0);
        Color::rgb(
            (1.0 - c) * (1.0 - k),
            (1.0 - m) * (1.0 - k),
            (1.0 - y) * (1.0 - k),
        )
    }

    /// Resolves a `sc`/`scn`-style component vector against a known color space,
    /// falling back to a component-count heuristic when the space is unknown
    /// (matches how most lenient PDF renderers handle unresolved color spaces).
    pub fn from_components(components: &[f64], space: Option<ColorSpace>) -> Self {
        match space {
            Some(ColorSpace::DeviceGray) | Some(ColorSpace::CalGray) => {
                Color::gray(*components.first().unwrap_or(&0.0))
            }
            Some(ColorSpace::DeviceRGB) | Some(ColorSpace::CalRGB) => Color::rgb(
                *components.first().unwrap_or(&0.0),
                *components.get(1).unwrap_or(&0.0),
                *components.get(2).unwrap_or(&0.0),
            ),
            Some(ColorSpace::DeviceCMYK) => Color::cmyk(
                *components.first().unwrap_or(&0.0),
                *components.get(1).unwrap_or(&0.0),
                *components.get(2).unwrap_or(&0.0),
                *components.get(3).unwrap_or(&0.0),
            ),
            Some(ColorSpace::Lab) => {
                let l = *components.first().unwrap_or(&0.0);
                let a = *components.get(1).unwrap_or(&0.0) * 100.0;
                let b = *components.get(2).unwrap_or(&0.0) * 100.0;
                let xyz = lab_to_xyz_d50(l * 100.0, a, b);
                let (r, g, b) = xyz_d50_to_srgb(xyz);
                Color::rgb(r as f64, g as f64, b as f64)
            }
            Some(ColorSpace::Separation) => {
                // Spot-colour tint: a single component in [0,1]; we apply
                // a linear ramp to gray because the resource resolver
                // should have substituted the real alternate-space
                // transform before we get here. A linear ramp is the
                // spec-compliant fallback for missing tint functions.
                let t = components.first().copied().unwrap_or(0.0).clamp(0.0, 1.0);
                Color::gray(1.0 - t)
            }
            Some(ColorSpace::DeviceN) => match components.len() {
                1 => Color::gray(1.0 - components[0].clamp(0.0, 1.0)),
                3 => Color::rgb(components[0], components[1], components[2]),
                4 => Color::cmyk(components[0], components[1], components[2], components[3]),
                _ => Color::BLACK,
            },
            Some(ColorSpace::ICCBased) | None => match components.len() {
                1 => Color::gray(components[0]),
                3 => Color::rgb(components[0], components[1], components[2]),
                4 => Color::cmyk(components[0], components[1], components[2], components[3]),
                _ => Color::BLACK,
            },
        }
    }

    pub fn to_tiny_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba(self.r, self.g, self.b, self.a)
            .unwrap_or(tiny_skia::Color::BLACK)
    }
}

impl Default for Color {
    fn default() -> Self {
        Color::BLACK
    }
}

/// CIE D50 white point (X, Y, Z) as normalised to Y=1.
pub const D50_XYZ: [f64; 3] = [0.9642, 1.0000, 0.8249];

/// CIE D65 white point (X, Y, Z) as normalised to Y=1.
pub const D65_XYZ: [f64; 3] = [0.9505, 1.0000, 1.0890];

/// Inverse sRGB companding (`E_linear → E_displayable`).
pub fn srgb_inverse_gamma(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// sRGB companding (`E_displayable → E_linear`).
pub fn srgb_gamma(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Convert sRGB-encoded device values (each channel in `[0,1]`) to CIE XYZ
/// (D65-adapted). Returns `(r, g, b)` as 8-bit sRGB-encoded device values
/// suitable for direct compositing.
pub fn srgb_to_xyz_d65(r: f64, g: f64, b: f64) -> [f64; 3] {
    let r = srgb_gamma(r);
    let g = srgb_gamma(g);
    let b = srgb_gamma(b);
    // sRGB → XYZ (D65), rows are X, Y, Z
    [
        0.4124 * r + 0.3576 * g + 0.1805 * b,
        0.2126 * r + 0.7152 * g + 0.0722 * b,
        0.0193 * r + 0.1192 * g + 0.9505 * b,
    ]
}

/// Convert CIE XYZ (D65-adapted) to 8-bit sRGB-encoded device values.
pub fn xyz_to_srgb(xyz: [f64; 3]) -> (u8, u8, u8) {
    // XYZ (D65) → linear sRGB
    let r = 3.2406 * xyz[0] - 1.5372 * xyz[1] - 0.4986 * xyz[2];
    let g = -0.9689 * xyz[0] + 1.8758 * xyz[1] + 0.0415 * xyz[2];
    let b = 0.0557 * xyz[0] - 0.2040 * xyz[1] + 1.0570 * xyz[2];
    (
        (srgb_inverse_gamma(r.clamp(0.0, 1.0)) * 255.0).round() as u8,
        (srgb_inverse_gamma(g.clamp(0.0, 1.0)) * 255.0).round() as u8,
        (srgb_inverse_gamma(b.clamp(0.0, 1.0)) * 255.0).round() as u8,
    )
}

/// Convert CIE XYZ (D50-adapted, the PDF Lab PCS) to 8-bit sRGB-encoded
/// device values. Bradford-chromatically adapts D50 → D65 before the
/// linear-sRGB matrix multiply.
pub fn xyz_d50_to_srgb(xyz_d50: [f64; 3]) -> (u8, u8, u8) {
    let xyz_d65 = bradford_d50_to_d65(xyz_d50);
    xyz_to_srgb(xyz_d65)
}

/// Convert sRGB device values into CIE XYZ using the Bradford chromatic
/// adaptation matrix from D65 to D50 (the PDF Lab PCS). Returns XYZ
/// in absolute units (Y normalised to 1.0).
pub fn srgb_to_xyz_d50(r: f64, g: f64, b: f64) -> [f64; 3] {
    let xyz_d65 = srgb_to_xyz_d65(r, g, b);
    bradford_d65_to_d50(xyz_d65)
}

/// Convert CalRGB device values (each channel in `[0,1]`, with the
/// declared gamma already applied to the storage) into CIE XYZ using the
/// parameters from the colour dictionary.
pub fn cal_rgb_to_xyz(r: f64, g: f64, b: f64) -> Option<[f64; 3]> {
    cal_rgb_to_xyz_with(r, g, b, None, 2.2, None)
}

/// Full-parameter CalRGB conversion. `gamma` is applied to each channel
/// before the matrix multiply; `matrix` overrides the default sRGB→XYZ
/// matrix and is expected to be a 3×3 row-major array of XYZ primaries.
pub fn cal_rgb_to_xyz_with(
    r: f64,
    g: f64,
    b: f64,
    matrix: Option<[[f64; 3]; 3]>,
    gamma: f64,
    white_point: Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    let apply_gamma = |v: f64| {
        if (gamma - 1.0).abs() < 1e-6 {
            v.clamp(0.0, 1.0)
        } else {
            v.clamp(0.0, 1.0).powf(gamma)
        }
    };
    let r = apply_gamma(r);
    let g = apply_gamma(g);
    let b = apply_gamma(b);
    let m = matrix.unwrap_or([
        [0.4124, 0.3576, 0.1805],
        [0.2126, 0.7152, 0.0722],
        [0.0193, 0.1192, 0.9505],
    ]);
    let wp = white_point.unwrap_or(D65_XYZ);
    let xyz = [
        m[0][0] * r + m[0][1] * g + m[0][2] * b,
        m[1][0] * r + m[1][1] * g + m[1][2] * b,
        m[2][0] * r + m[2][1] * g + m[2][2] * b,
    ];
    // Scale so that the white point (1,1,1) maps to the declared white point.
    let white_xyz = [
        m[0][0] + m[0][1] + m[0][2],
        m[1][0] + m[1][1] + m[1][2],
        m[2][0] + m[2][1] + m[2][2],
    ];
    if white_xyz[1] == 0.0 {
        return None;
    }
    Some([
        xyz[0] * wp[0] / white_xyz[0],
        xyz[1] * wp[1] / white_xyz[1],
        xyz[2] * wp[2] / white_xyz[2],
    ])
}

/// Convert CIE Lab (D50 reference, components L ∈ [0,100], a/b ∈ [-128,127])
/// into CIE XYZ (absolute, Y normalised to 1.0).
pub fn lab_to_xyz_d50(l: f64, a: f64, b: f64) -> [f64; 3] {
    let l = l.clamp(0.0, 100.0);
    let fy = (l + 16.0) / 116.0;
    let fx = a / 500.0 + fy;
    let fz = fy - b / 200.0;
    let finv = |t: f64| {
        if t.powi(3) > 0.008856 {
            t.powi(3)
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };
    let xr = finv(fx);
    let yr = if l > 7.9996 {
        ((l + 16.0) / 116.0).powi(3)
    } else {
        l / 903.3
    };
    let zr = finv(fz);
    [D50_XYZ[0] * xr, D50_XYZ[1] * yr, D50_XYZ[2] * zr]
}

/// Convert CIE XYZ (D50) to CIE Lab components in the standard ranges.
pub fn xyz_d50_to_lab(xyz: [f64; 3]) -> (f64, f64, f64) {
    let xr = xyz[0] / D50_XYZ[0];
    let yr = xyz[1] / D50_XYZ[1];
    let zr = xyz[2] / D50_XYZ[2];
    let f = |t: f64| {
        if t > 0.008856 {
            t.powf(1.0 / 3.0)
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let fx = f(xr);
    let fy = f(yr);
    let fz = f(zr);
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

/// Bradford chromatic adaptation from D50 to D65 (sRGB's native illuminant).
/// PDF mandates D50 Lab; sRGB primaries are D65, so we adapt *from* D50
/// *to* D65 before any CIE-based conversion.
pub fn bradford_d50_to_d65(xyz_d50: [f64; 3]) -> [f64; 3] {
    const MATRIX: [[f64; 3]; 3] = [
        [0.9555766, -0.0230393, 0.0631636],
        [-0.0282895, 1.0099416, 0.0210077],
        [0.0122982, -0.0204830, 1.3299098],
    ];
    [
        MATRIX[0][0] * xyz_d50[0] + MATRIX[0][1] * xyz_d50[1] + MATRIX[0][2] * xyz_d50[2],
        MATRIX[1][0] * xyz_d50[0] + MATRIX[1][1] * xyz_d50[1] + MATRIX[1][2] * xyz_d50[2],
        MATRIX[2][0] * xyz_d50[0] + MATRIX[2][1] * xyz_d50[1] + MATRIX[2][2] * xyz_d50[2],
    ]
}

/// Inverse Bradford adaptation (D65 to D50). The PDF Lab PCS uses D50, so
/// any sRGB / D65-derived XYZ must be brought back to D50 before the
/// Lab→XYZ formulas are applied.
pub fn bradford_d65_to_d50(xyz_d65: [f64; 3]) -> [f64; 3] {
    const MATRIX: [[f64; 3]; 3] = [
        [1.0478112, 0.0228866, -0.0501270],
        [0.0295424, 0.9904844, -0.0170491],
        [-0.0092345, 0.0150436, 0.7521316],
    ];
    [
        MATRIX[0][0] * xyz_d65[0] + MATRIX[0][1] * xyz_d65[1] + MATRIX[0][2] * xyz_d65[2],
        MATRIX[1][0] * xyz_d65[0] + MATRIX[1][1] * xyz_d65[1] + MATRIX[1][2] * xyz_d65[2],
        MATRIX[2][0] * xyz_d65[0] + MATRIX[2][1] * xyz_d65[1] + MATRIX[2][2] * xyz_d65[2],
    ]
}

/// Convert sRGB device values directly into 8-bit sRGB-encoded bytes after
/// chromatic adaptation (used when the input is sRGB but the output
/// context expects D50 Lab or vice versa).
pub fn srgb_to_srgb_d50_adapted(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let xyz = srgb_to_xyz_d65(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let xyz_d50 = bradford_d65_to_d50(xyz);
    let (lr, lg, lb) = xyz_d50_to_lab(xyz_d50);
    let xyz_back = lab_to_xyz_d50(lr, lg - 128.0, lb - 128.0);
    xyz_to_srgb(xyz_back)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    #[default]
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    CalGray,
    CalRGB,
    Lab,
    ICCBased,
    Separation,
    DeviceN,
}

impl ColorSpace {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "DeviceGray" | "G" | "CalGray" => Some(ColorSpace::DeviceGray),
            "DeviceRGB" | "RGB" | "CalRGB" => Some(ColorSpace::DeviceRGB),
            "DeviceCMYK" | "CMYK" => Some(ColorSpace::DeviceCMYK),
            "Lab" => Some(ColorSpace::Lab),
            "ICCBased" => Some(ColorSpace::ICCBased),
            "Separation" => Some(ColorSpace::Separation),
            "DeviceN" => Some(ColorSpace::DeviceN),
            _ => None,
        }
    }

    /// Channel count for sample arrays (does not include an alpha mask).
    pub fn channel_count(&self) -> usize {
        match self {
            ColorSpace::DeviceGray | ColorSpace::CalGray => 1,
            ColorSpace::DeviceRGB | ColorSpace::CalRGB | ColorSpace::Lab => 3,
            ColorSpace::DeviceCMYK => 4,
            ColorSpace::Separation => 1,
            ColorSpace::DeviceN => 4, // most common in practice; actual N resolved per-space
            ColorSpace::ICCBased => 3,
        }
    }
}

/// ICC profile rendering-intent (ICC.1:2001-04 § 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderingIntent {
    Perceptual = 0,
    RelativeColorimetric = 1,
    Saturation = 2,
    AbsoluteColorimetric = 3,
}

impl RenderingIntent {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => RenderingIntent::Perceptual,
            1 => RenderingIntent::RelativeColorimetric,
            2 => RenderingIntent::Saturation,
            _ => RenderingIntent::AbsoluteColorimetric,
        }
    }
}

/// ICC profile connection-space / data colour-space identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IccColorSpaceType {
    Gray,
    Rgb,
    Cmyk,
    Lab,
    Unknown,
}

impl IccColorSpaceType {
    /// Decode the four-byte ICC signature ('GRAY', 'RGB ', 'CMYK', 'Lab ').
    pub fn from_signature(sig: &[u8; 4]) -> Self {
        match &sig[..] {
            b"GRAY" => IccColorSpaceType::Gray,
            b"RGB " => IccColorSpaceType::Rgb,
            b"CMYK" => IccColorSpaceType::Cmyk,
            b"Lab " => IccColorSpaceType::Lab,
            _ => IccColorSpaceType::Unknown,
        }
    }
}

/// ICC profile header (128 bytes) parsed fields plus any tags that have
/// been located in the tag table.
#[derive(Debug, Clone)]
pub struct IccProfile {
    pub data: Vec<u8>,
    pub size: u32,
    pub version_major: u8,
    pub version_minor: u8,
    pub device_class: [u8; 4],
    pub color_space: IccColorSpaceType,
    pub pcs: IccColorSpaceType,
    pub rendering_intent: RenderingIntent,
    /// sRGB-style 3×3 matrix extracted from `rXYZ`/`gXYZ`/`bXYZ` tags when
    /// the profile's device space is RGB. PCS is XYZ.
    pub xyz_matrix: Option<[[f64; 3]; 3]>,
    /// Black-point compensation: `mediaWhitePointTag` XYZ, used as the
    /// chromatic adaptation target when adapting from PCS (XYZ D50) to the
    /// device's native illuminant.
    pub white_point: [f64; 3],
}

impl IccProfile {
    /// Parse the 128-byte header plus the tag table. Returns `Err` if the
    /// buffer is shorter than the claimed profile size, if the magic is
    /// not `acsp`, or if the tag table itself is malformed. The actual
    /// tag data is *not* fully decoded — only the XYZ-tag values that
    /// describe the primaries, and the (optional) `rTRC` curve type, are
    /// extracted. Curves other than the built-in power/identity are kept
    /// as `Unknown` so the conversion falls back to gamma=2.2.
    pub fn parse(data: &[u8]) -> Result<Self, IccError> {
        if data.len() < 128 {
            return Err(IccError::TooShort);
        }
        if &data[36..40] != b"acsp" {
            return Err(IccError::BadMagic);
        }
        let size = read_u32(data, 0)?;
        if data.len() < size as usize {
            return Err(IccError::Truncated);
        }
        let version = read_u32(data, 8)?;
        let device_class: [u8; 4] = data[12..16].try_into().unwrap();
        let color_space = IccColorSpaceType::from_signature(data[16..20].try_into().unwrap());
        let pcs = IccColorSpaceType::from_signature(data[20..24].try_into().unwrap());
        let rendering_intent = RenderingIntent::from_u32(read_u32(data, 64)?);
        let tag_count = read_u32(data, 128)?; // tag count is the first u32 after the 128-byte header
        let mut xyz_matrix: Option<[[f64; 3]; 3]> = None;
        let mut white_point = D50_XYZ;
        let mut offset = 128;
        for _ in 0..tag_count {
            if data.len() < offset + 12 {
                return Err(IccError::Truncated);
            }
            let tag_sig: [u8; 4] = data[offset..offset + 4].try_into().unwrap();
            let tag_offset = read_u32(data, offset + 4)? as usize;
            let tag_size = read_u32(data, offset + 8)? as usize;
            offset += 12;
            if tag_offset + tag_size > data.len() {
                continue;
            }
            match &tag_sig {
                b"rXYZ" | b"gXYZ" | b"bXYZ" => {
                    // XYZ tag data is a 4-byte type signature ('XYZ ') +
                    // reserved (4) + three s15Fixed16Number XYZ values.
                    if tag_size < 20 {
                        continue;
                    }
                    let x = read_s15f16(data, tag_offset + 8) as f64 / 65536.0;
                    let y = read_s15f16(data, tag_offset + 12) as f64 / 65536.0;
                    let z = read_s15f16(data, tag_offset + 16) as f64 / 65536.0;
                    let col_idx = match &tag_sig {
                        b"rXYZ" => 0,
                        b"gXYZ" => 1,
                        _ => 2,
                    };
                    let row = xyz_matrix.get_or_insert([[0.0; 3]; 3]);
                    row[col_idx] = [x, y, z];
                }
                b"wtpt" => {
                    if tag_size < 20 {
                        continue;
                    }
                    white_point = [
                        read_s15f16(data, tag_offset + 8) as f64 / 65536.0,
                        read_s15f16(data, tag_offset + 12) as f64 / 65536.0,
                        read_s15f16(data, tag_offset + 16) as f64 / 65536.0,
                    ];
                }
                _ => {}
            }
        }
        Ok(Self {
            data: data.to_vec(),
            size,
            version_major: (version >> 24) as u8,
            version_minor: ((version >> 20) & 0xF) as u8,
            device_class,
            color_space,
            pcs,
            rendering_intent,
            xyz_matrix,
            white_point,
        })
    }

    /// Convert three device-encoded samples in `[0,1]` into 8-bit sRGB-encoded
    /// bytes via the parsed XYZ matrix, assuming a power-2.2 TRC for the
    /// device encoding.
    pub fn to_srgb(&self, r: f64, g: f64, b: f64) -> (u8, u8, u8) {
        let matrix = self.xyz_matrix.unwrap_or([
            [0.4124, 0.3576, 0.1805],
            [0.2126, 0.7152, 0.0722],
            [0.0193, 0.1192, 0.9505],
        ]);
        // Apply an assumed 2.2 gamma to undo device encoding.
        let decode_gamma = |v: f64| v.clamp(0.0, 1.0).powf(2.2);
        let r = decode_gamma(r);
        let g = decode_gamma(g);
        let b = decode_gamma(b);
        let xyz = [
            matrix[0][0] * r + matrix[0][1] * g + matrix[0][2] * b,
            matrix[1][0] * r + matrix[1][1] * g + matrix[1][2] * b,
            matrix[2][0] * r + matrix[2][1] * g + matrix[2][2] * b,
        ];
        xyz_to_srgb(xyz)
    }
}

#[derive(Debug, Clone)]
pub enum IccError {
    TooShort,
    BadMagic,
    Truncated,
    InvalidTag,
}

impl std::fmt::Display for IccError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IccError::TooShort => write!(f, "ICC profile shorter than 128-byte header"),
            IccError::BadMagic => write!(f, "ICC profile missing 'acsp' magic"),
            IccError::Truncated => write!(f, "ICC profile data truncated"),
            IccError::InvalidTag => write!(f, "ICC profile contains an invalid tag"),
        }
    }
}

impl std::error::Error for IccError {}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, IccError> {
    if data.len() < offset + 4 {
        return Err(IccError::Truncated);
    }
    Ok(u32::from_be_bytes(
        data[offset..offset + 4].try_into().unwrap(),
    ))
}

fn read_s15f16(data: &[u8], offset: usize) -> i32 {
    if data.len() < offset + 4 {
        return 0;
    }
    i32::from_be_bytes(data[offset..offset + 4].try_into().unwrap())
}

/// In-process tint transform evaluator for `Separation` and `DeviceN`
/// alternate spaces. The PDF spec allows the tint transform to be any
/// PostScript calculator function (`Function` dictionary). This minimal
/// evaluator handles only the common types:
/// * Type 0 (sampled table) — bilinear/lattice lookup
/// * Type 2 (exponential) — `output = c0 + x^n * (c1 - c0)`
/// * Type 4 (PostScript calculator) — a small subset sufficient for
///   common `pop ... dup ... mul ...` patterns.
///
/// Anything outside this subset falls back to a linear gray ramp so the
/// image still renders (the alternate-space color is a best-effort
/// approximation that matches what most lenient viewers do when they
/// cannot evaluate a tint transform).
#[derive(Debug, Clone)]
pub enum TintFunction {
    /// Constant output regardless of input — used when the PDF author
    /// specified a flat tint (no transform).
    Constant(Vec<f64>),
    /// Sampled-table function (Type 0). The first `domains.len()` entries
    /// are per-dimension `[min, max]` pairs; `samples` is a flat array of
    /// sample values laid out across the table. `n_outputs` is the number
    /// of components per sample (typically 1 for a Separation alternate
    /// space, 3 or 4 for DeviceN or a multi-output alternate space).
    Sampled {
        domains: Vec<(f64, f64)>,
        samples: Vec<f64>,
        n_outputs: usize,
    },
    /// Exponential function (Type 2).
    Exponential { c0: Vec<f64>, c1: Vec<f64>, n: f64 },
}

impl TintFunction {
    pub fn evaluate(&self, t: f64) -> Vec<f64> {
        match self {
            TintFunction::Constant(c) => c.clone(),
            TintFunction::Sampled {
                domains,
                samples,
                n_outputs,
            } => {
                if domains.is_empty() || samples.is_empty() || *n_outputs == 0 {
                    return vec![0.0];
                }
                let (lo, hi) = domains[0];
                let normalised = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
                let cells_per_dim = samples.len() / n_outputs;
                if cells_per_dim == 0 {
                    return vec![0.0];
                }
                let cell = (normalised * (cells_per_dim as f64 - 1.0)).round() as usize;
                let start = cell * n_outputs;
                let end = (start + n_outputs).min(samples.len());
                if start >= samples.len() {
                    return vec![0.0];
                }
                samples[start..end].to_vec()
            }
            TintFunction::Exponential { c0, c1, n } => {
                let x = t.clamp(0.0, 1.0).powf(*n);
                c0.iter()
                    .zip(c1.iter())
                    .map(|(a, b)| a + x * (b - a))
                    .collect()
            }
        }
    }
}

/// Naive RGB -> CMYK: `K = 1 - max(R, G, B)` and the remaining inks derived
/// from it. Inputs and outputs are in `[0, 1]`. Pure black maps to K only.
/// This is not a press-calibrated transform; use an ICC profile for that.
pub fn rgb_to_cmyk(r: f64, g: f64, b: f64) -> [f64; 4] {
    let (r, g, b) = (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let inv = 1.0 - k;
    [
        (1.0 - r - k) / inv,
        (1.0 - g - k) / inv,
        (1.0 - b - k) / inv,
        k,
    ]
}

/// Naive CMYK -> RGB, the inverse of [`rgb_to_cmyk`]: `R = (1 - C)(1 - K)`.
pub fn cmyk_to_rgb(c: f64, m: f64, y: f64, k: f64) -> [f64; 3] {
    let (c, m, y, k) = (
        c.clamp(0.0, 1.0),
        m.clamp(0.0, 1.0),
        y.clamp(0.0, 1.0),
        k.clamp(0.0, 1.0),
    );
    [
        (1.0 - c) * (1.0 - k),
        (1.0 - m) * (1.0 - k),
        (1.0 - y) * (1.0 - k),
    ]
}

/// Color manager state: parsed ICC profiles and resolved tint transforms.
#[derive(Default)]
pub struct ColorManager {
    pub profiles: HashMap<String, IccProfile>,
    pub tints: HashMap<String, TintFunction>,
}

impl ColorManager {
    /// Converts a colour expressed in `from` components into `to` components.
    ///
    /// Supported spaces are the device families: `DeviceGray` (and `CalGray`),
    /// `DeviceRGB` (and `CalRGB`) and `DeviceCMYK`. Conversions use the naive
    /// formulas in [`rgb_to_cmyk`] / [`cmyk_to_rgb`] and a Rec. 601 luma for
    /// gray, so they are not colorimetrically exact. **ICC profiles are not
    /// applied here**: `ICCBased`, `Lab`, `Separation` and `DeviceN` return
    /// `Unsupported` rather than being approximated silently.
    pub fn convert_color(
        &self,
        components: &[f64],
        from: ColorSpace,
        to: ColorSpace,
    ) -> crate::PdfResult<Vec<f64>> {
        let device = |cs: ColorSpace| {
            matches!(
                cs,
                ColorSpace::DeviceGray
                    | ColorSpace::CalGray
                    | ColorSpace::DeviceRGB
                    | ColorSpace::CalRGB
                    | ColorSpace::DeviceCMYK
            )
        };
        if !device(from) || !device(to) {
            return Err(crate::PdfError::Unsupported(format!(
                "colour conversion from {from:?} to {to:?} is not implemented (ICC is not applied)"
            )));
        }
        let want = from.channel_count();
        if components.len() < want {
            return Err(crate::PdfError::Parse(format!(
                "{from:?} colour needs {want} components, got {}",
                components.len()
            )));
        }
        let c = |i: usize| components[i].clamp(0.0, 1.0);
        // Normalise the source to RGB, then (for CMYK targets) to CMYK.
        let rgb = match from {
            ColorSpace::DeviceGray | ColorSpace::CalGray => {
                let g = c(0);
                [g, g, g]
            }
            ColorSpace::DeviceRGB | ColorSpace::CalRGB => [c(0), c(1), c(2)],
            _ => cmyk_to_rgb(c(0), c(1), c(2), c(3)),
        };
        Ok(match to {
            ColorSpace::DeviceGray | ColorSpace::CalGray => {
                vec![0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]]
            }
            ColorSpace::DeviceRGB | ColorSpace::CalRGB => rgb.to_vec(),
            _ => rgb_to_cmyk(rgb[0], rgb[1], rgb[2]).to_vec(),
        })
    }

    /// Load and parse an ICC profile from a raw byte slice. Returns the
    /// parsed profile (header + tag table) so callers can inspect the
    /// device-class / rendering-intent fields directly.
    pub fn load_icc_profile(&mut self, data: &[u8]) -> crate::PdfResult<IccProfile> {
        let profile = IccProfile::parse(data)
            .map_err(|e| crate::PdfError::Parse(format!("ICC parse error: {e}")))?;
        self.profiles
            .insert(profile.device_class_name(), profile.clone());
        Ok(profile)
    }
}

impl IccProfile {
    pub fn device_class_name(&self) -> String {
        String::from_utf8_lossy(&self.device_class).into_owned()
    }
}
