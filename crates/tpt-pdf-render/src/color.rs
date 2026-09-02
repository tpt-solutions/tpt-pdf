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
            None => match components.len() {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    #[default]
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    CalGray,
    CalRGB,
}

impl ColorSpace {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "DeviceGray" | "G" | "CalGray" => Some(ColorSpace::DeviceGray),
            "DeviceRGB" | "RGB" | "CalRGB" => Some(ColorSpace::DeviceRGB),
            "DeviceCMYK" | "CMYK" => Some(ColorSpace::DeviceCMYK),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct ColorManager {
    pub profiles: HashMap<String, IccProfile>,
}

impl ColorManager {
    /// Basic space-to-space conversion via RGB as the intermediate representation.
    /// ICC-profile-aware conversion is out of scope for basic rendering (Phase 6).
    pub fn convert_color(
        &self,
        color: &Color,
        _from: &ColorSpace,
        _to: &ColorSpace,
    ) -> crate::PdfResult<Color> {
        Ok(*color)
    }

    pub fn load_icc_profile(&mut self, _data: &[u8]) -> crate::PdfResult<()> {
        Err(crate::PdfError::Unsupported(
            "ICC profile loading is not implemented until Phase 6".into(),
        ))
    }
}

pub struct IccProfile {
    pub data: Vec<u8>,
    pub color_space: ColorSpaceType,
    pub rendering_intent: RenderingIntent,
}

pub enum ColorSpaceType {
    Gray,
    Rgb,
    Cmyk,
    Lab,
}

pub enum RenderingIntent {
    AbsoluteColorimetric,
    RelativeColorimetric,
    Perceptual,
    Saturation,
}
