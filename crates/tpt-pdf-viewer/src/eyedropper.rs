use tpt_pdf_render::target::Bitmap;

#[derive(Debug, Clone, Copy)]
pub struct SampledColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl SampledColor {
    pub fn hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Naive RGB→CMYK. Not color-managed, but adequate for an eyedropper preview.
    pub fn cmyk(&self) -> (u8, u8, u8, u8) {
        tpt_pdf_render::print::rgb_to_cmyk(self.r, self.g, self.b)
    }

    /// Best-effort spot-color name. Matches against a small built-in palette
    /// (Pantone-like). Returns None if no close match.
    pub fn spot_name(&self) -> Option<&'static str> {
        const PALETTE: &[(&str, u8, u8, u8)] = &[
            ("Process Yellow", 255, 237, 0),
            ("Process Magenta", 237, 28, 84),
            ("Process Cyan", 0, 174, 199),
            ("Reflex Blue", 0, 32, 122),
            ("Warm Red", 251, 65, 49),
            ("Black 6", 16, 24, 32),
            ("Cool Gray 1", 217, 217, 214),
            ("Bright Red", 219, 0, 0),
        ];
        let mut best: Option<(&'static str, i32)> = None;
        for (name, r, g, b) in PALETTE {
            let dr = self.r as i32 - *r as i32;
            let dg = self.g as i32 - *g as i32;
            let db = self.b as i32 - *b as i32;
            let dist = dr * dr + dg * dg + db * db;
            if best.map(|(_, d)| dist < d).unwrap_or(true) {
                best = Some((*name, dist));
            }
        }
        match best {
            Some((name, d)) if d < 32 * 32 * 3 => Some(name),
            _ => None,
        }
    }
}

pub fn sample(bitmap: &Bitmap, x: u32, y: u32) -> Option<SampledColor> {
    if x >= bitmap.width || y >= bitmap.height {
        return None;
    }
    let stride = (bitmap.width as usize) * 4;
    let idx = (y as usize) * stride + (x as usize) * 4;
    if idx + 3 >= bitmap.data.len() {
        return None;
    }
    Some(SampledColor {
        r: bitmap.data[idx],
        g: bitmap.data[idx + 1],
        b: bitmap.data[idx + 2],
        a: bitmap.data[idx + 3],
    })
}
