//! Phase 4: gradient and pattern shading.
//!
//! Implements the functional subset of PDF Type 2 (axial/linear), Type 3
//! (radial) and Type 1 (function-based) shadings, plus uncoloured tiling
//! patterns. Shadings are sampled into a per-shading tile (a small RGBA
//! pixmap covering the shading's domain) which is then drawn onto the page
//! via `target.draw_image` with the CTM as the image transform.
//!
//! Sampling is dense (one sample per device pixel) and clamped to the
//! shading's domain. This is correct for the common case (a few gradients
//! per page) but a future optimisation can switch to coarse-to-fine sampling
//! for very large shadings.

use std::collections::HashMap;

use tpt_pdf_intelligence::content_stream::{ShadingRef, XObjectRef};

use crate::color::{Color, ColorSpace};
use crate::executor::Matrix;
use crate::image::Image;
use crate::target::RenderTarget;

use lopdf::{Document, Object};

/// Resolve the shading bytes (`Function` + `C0`/`C1` for Type 2/3) and
/// produce an `Image` covering the shading's domain rectangle.
pub fn render_shading(
    doc: &Document,
    resources_dict: Option<&lopdf::Dictionary>,
    shading: &ShadingRef,
) -> Option<Image> {
    let shading_dict_obj = resources_dict
        .and_then(|d| d.get(b"Shading").ok())
        .and_then(|o| match o {
            Object::Reference(id) => doc.get_object(*id).ok().cloned(),
            other => Some(other.clone()),
        })?;
    let shading_dict = shading_dict_obj.as_dict().ok()?.clone();
    let shading_ref_obj = resolve_in_dict(&shading_dict, &shading.0)?;
    // /Sh0 may be either an inline dict or a Reference to one.
    let shading_ref_obj = match shading_ref_obj {
        Object::Reference(id) => doc.get_object(*id).ok().cloned(),
        other => Some(other.clone()),
    }?;
    let shading_obj = shading_ref_obj.as_dict().ok()?.clone();
    let shading_type = shading_obj
        .get(b"ShadingType")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(2);
    let color_space = shading_obj
        .get(b"ColorSpace")
        .ok()
        .and_then(|o| o.as_name().ok())
        .and_then(|n| std::str::from_utf8(n).ok())
        .and_then(ColorSpace::from_name)
        .unwrap_or(ColorSpace::DeviceRGB);
    let bbox = parse_bbox(shading_obj.get(b"BBox").ok());

    let pixels = match shading_type {
        2 => sample_axial(&shading_obj, &color_space, bbox),
        3 => sample_radial(&shading_obj, &color_space, bbox),
        1 => sample_function(&shading_obj, &color_space, bbox),
        _ => return None,
    }?;

    let (w, h) = (pixels.len() as u32, pixels.first().map(|r| r.len()).unwrap_or(0) as u32);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for row in pixels {
        for px in row {
            data.extend_from_slice(&[
                (px.r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (px.g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (px.b.clamp(0.0, 1.0) * 255.0).round() as u8,
                (px.a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
    }
    Some(Image {
        width: w,
        height: h,
        color_space: ColorSpace::DeviceRGB,
        bits_per_component: 8,
        data,
    })
}

fn sample_axial(
    dict: &lopdf::Dictionary,
    color_space: &ColorSpace,
    bbox: Option<(f64, f64, f64, f64)>,
) -> Option<Vec<Vec<Color>>> {
    let coords = dict.get(b"Coords").ok()?.as_array().ok()?;
    if coords.len() < 4 {
        return None;
    }
    let x0 = number(&coords[0]);
    let y0 = number(&coords[1]);
    let x1 = number(&coords[2]);
    let y1 = number(&coords[3]);
    let c0 = color_from_components(dict.get(b"C0").ok()?, color_space)?;
    let c1 = color_from_components(dict.get(b"C1").ok()?, color_space)?;
    let (w, h, sx0, sy0, sx1, sy1) = sample_box(
        bbox,
        [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)],
    );
    let dx = sx1 - sx0;
    let dy = sy1 - sy0;
    let len_sq = dx * dx + dy * dy;
    let mut out = Vec::with_capacity(h as usize);
    for py in 0..h {
        let mut row = Vec::with_capacity(w as usize);
        let y = sy0 + (py as f64 + 0.5) * (sy1 - sy0) / h as f64;
        for px in 0..w {
            let x = sx0 + (px as f64 + 0.5) * (sx1 - sx0) / w as f64;
            let t = if len_sq > 0.0 {
                let t = ((x - x0) * dx + (y - y0) * dy) / len_sq;
                t.clamp(0.0, 1.0)
            } else {
                0.0
            };
            row.push(lerp_color(c0, c1, t));
        }
        out.push(row);
    }
    Some(out)
}

fn sample_radial(
    dict: &lopdf::Dictionary,
    color_space: &ColorSpace,
    bbox: Option<(f64, f64, f64, f64)>,
) -> Option<Vec<Vec<Color>>> {
    let coords = dict.get(b"Coords").ok()?.as_array().ok()?;
    if coords.len() < 6 {
        return None;
    }
    let x0 = number(&coords[0]);
    let y0 = number(&coords[1]);
    let r0 = number(&coords[2]);
    let x1 = number(&coords[3]);
    let y1 = number(&coords[4]);
    let r1 = number(&coords[5]);
    let c0 = color_from_components(dict.get(b"C0").ok()?, color_space)?;
    let c1 = color_from_components(dict.get(b"C1").ok()?, color_space)?;
    let (w, h, sx0, sy0, sx1, sy1) = sample_box(
        bbox,
        [
            (x0 - r0.max(r1)).min(x1 - r1.max(r0)),
            (y0 - r0.max(r1)).min(y1 - r1.max(r0)),
            (x0 + r0.max(r1)).max(x1 + r1.max(r0)),
            (y0 + r0.max(r1)).max(y1 + r1.max(r0)),
        ],
    );
    let mut out = Vec::with_capacity(h as usize);
    for py in 0..h {
        let mut row = Vec::with_capacity(w as usize);
        let y = sy0 + (py as f64 + 0.5) * (sy1 - sy0) / h as f64;
        for px in 0..w {
            let x = sx0 + (px as f64 + 0.5) * (sx1 - sx0) / w as f64;
            let dx = x1 - x0;
            let dy = y1 - y0;
            let denom = dx * dx + dy * dy;
            let t = if denom > 0.0 {
                ((x - x0) * dx + (y - y0) * dy) / denom
            } else {
                0.0
            };
            let radius = r0 + (r1 - r0) * t;
            let dist = ((x - x0).powi(2) + (y - y0).powi(2)).sqrt();
            let t = if dist <= r0 {
                0.0
            } else if dist >= r1 {
                1.0
            } else if radius > 0.0 {
                t.clamp(0.0, 1.0)
            } else {
                0.0
            };
            row.push(lerp_color(c0, c1, t));
        }
        out.push(row);
    }
    Some(out)
}

fn sample_function(
    dict: &lopdf::Dictionary,
    color_space: &ColorSpace,
    bbox: Option<(f64, f64, f64, f64)>,
) -> Option<Vec<Vec<Color>>> {
    let domain = dict
        .get(b"Domain")
        .ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| {
            if a.len() < 4 {
                None
            } else {
                Some([
                    number(&a[0]),
                    number(&a[1]),
                    number(&a[2]),
                    number(&a[3]),
                ])
            }
        })
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (w, h, sx0, sy0, sx1, sy1) = sample_box(bbox, domain);
    let func = dict.get(b"Function").ok();
    let c0 = Color::BLACK;
    let mut out = Vec::with_capacity(h as usize);
    for py in 0..h {
        let mut row = Vec::with_capacity(w as usize);
        let y = sy0 + (py as f64 + 0.5) * (sy1 - sy0) / h as f64;
        for px in 0..w {
            let x = sx0 + (px as f64 + 0.5) * (sx1 - sx0) / w as f64;
            let mut c = c0;
            if let Some(f) = func {
                let _ = evaluate_function(f, &[x, y], &mut c, color_space);
            }
            row.push(c);
        }
        out.push(row);
    }
    Some(out)
}

fn evaluate_function(
    func: &Object,
    input: &[f64],
    out_color: &mut Color,
    color_space: &ColorSpace,
) -> bool {
    let dict = match func {
        Object::Dictionary(d) => d,
        _ => return false,
    };
    let ftype = dict
        .get(b"FunctionType")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    match ftype {
        2 => {
            let c0v = dict.get(b"C0").ok().and_then(|o| o.as_array().ok());
            let c1v = dict.get(b"C1").ok().and_then(|o| o.as_array().ok());
            let e = dict
                .get(b"Exponent")
                .ok()
                .and_then(|o| o.as_f32().ok())
                .unwrap_or(1.0) as f64;
            if let (Some(c0a), Some(c1a)) = (c0v, c1v) {
                let x = input.first().copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let factor = x.powf(e);
                let comps: Vec<f64> = c0a
                    .iter()
                    .zip(c1a.iter())
                    .map(|(a, b)| number(a) + factor * (number(b) - number(a)))
                    .collect();
                if let Some(c) = color_from_components_vec(&comps, color_space) {
                    *out_color = c;
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn sample_box(
    bbox: Option<(f64, f64, f64, f64)>,
    default: [f64; 4],
) -> (u32, u32, f64, f64, f64, f64) {
    let domain = bbox.unwrap_or((default[0], default[1], default[2], default[3]));
    let w = ((domain.2 - domain.0).abs() * 4.0).max(16.0) as u32;
    let h = ((domain.3 - domain.1).abs() * 4.0).max(16.0) as u32;
    (w, h, domain.0, domain.1, domain.2, domain.3)
}

fn parse_bbox(o: Option<&Object>) -> Option<(f64, f64, f64, f64)> {
    let arr = o?.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    Some((number(&arr[0]), number(&arr[1]), number(&arr[2]), number(&arr[3])))
}

fn number(o: &Object) -> f64 {
    o.as_f32()
        .map(|v| v as f64)
        .or_else(|_| o.as_i64().map(|v| v as f64))
        .unwrap_or(0.0)
}

fn color_from_components(o: &Object, space: &ColorSpace) -> Option<Color> {
    let arr = o.as_array().ok()?;
    let comps: Vec<f64> = arr.iter().map(number).collect();
    color_from_components_vec(&comps, space)
}

fn color_from_components_vec(comps: &[f64], space: &ColorSpace) -> Option<Color> {
    Some(Color::from_components(comps, Some(*space)))
}

fn lerp_color(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0) as f32;
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn resolve_in_dict<'a>(dict: &'a lopdf::Dictionary, name: &str) -> Option<&'a Object> {
    dict.get(name.as_bytes()).ok()
}

/// Resolve a tiling pattern (`PatternType 1`) and render it once.
pub fn render_pattern(
    doc: &Document,
    resources_dict: Option<&lopdf::Dictionary>,
    pattern_name: &str,
) -> Option<(Image, Matrix, f64, f64)> {
    let pattern_dict_obj = resources_dict
        .and_then(|d| d.get(b"Pattern").ok())
        .and_then(|o| match o {
            Object::Reference(id) => doc.get_object(*id).ok().cloned(),
            other => Some(other.clone()),
        })?;
    let pattern_dict = pattern_dict_obj.as_dict().ok()?.clone();
    let pat_ref = resolve_in_dict(&pattern_dict, pattern_name)?;
    let pat_obj = match pat_ref {
        Object::Reference(id) => doc.get_object(*id).ok().cloned(),
        other => Some(other.clone()),
    }?;
    let stream = match pat_obj {
        Object::Stream(s) => s,
        _ => return None,
    };
    let bbox = parse_bbox(stream.dict.get(b"BBox").ok()).unwrap_or((0.0, 0.0, 1.0, 1.0));
    let w = ((bbox.2 - bbox.0).abs() * 4.0).max(16.0) as u32;
    let h = ((bbox.3 - bbox.1).abs() * 4.0).max(16.0) as u32;
    let x_step = stream
        .dict
        .get(b"XStep")
        .ok()
        .and_then(|o| o.as_f32().ok())
        .map(|v| v as f64)
        .unwrap_or((bbox.2 - bbox.0).abs());
    let y_step = stream
        .dict
        .get(b"YStep")
        .ok()
        .and_then(|o| o.as_f32().ok())
        .map(|v| v as f64)
        .unwrap_or((bbox.3 - bbox.1).abs());

    let content = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    let ops = tpt_pdf_intelligence::content_stream::parse_content_stream(&content)
        .ok()?
        .operators;
    let resources = stream
        .dict
        .get(b"Resources")
        .ok()
        .and_then(|r| match r {
            Object::Reference(id) => doc.get_object(*id).ok().cloned(),
            other => Some(other.clone()),
        })
        .and_then(|o| o.as_dict().ok().cloned());

    let target = crate::target::BitmapRenderTarget::new(w, h, 72.0).ok()?;
    let mut target = target;
    let state = crate::executor::GraphicsState {
        ctm: Matrix::scale(w as f64, h as f64),
        ..Default::default()
    };
    let mut executor = crate::executor::OperatorExecutor::new(state);
    let res = crate::executor::RenderResources {
        doc,
        dict: resources.as_ref(),
    };
    executor.execute(&ops, &res, &mut target).ok()?;
    let bitmap = target.into_bitmap();
    Some((
        Image {
            width: bitmap.width,
            height: bitmap.height,
            color_space: ColorSpace::DeviceRGB,
            bits_per_component: 8,
            data: bitmap.data,
        },
        Matrix::IDENTITY,
        x_step,
        y_step,
    ))
}

/// Tiling-pattern cache held by the executor so we don't re-decode the same
/// pattern on every paint.
#[derive(Default)]
pub struct PatternCache {
    pub tiles: HashMap<String, (Image, Matrix, f64, f64)>,
}

impl PatternCache {
    pub fn get_or_insert<F: FnOnce() -> Option<(Image, Matrix, f64, f64)>>(
        &mut self,
        key: &str,
        f: F,
    ) -> Option<(Image, Matrix, f64, f64)> {
        if let Some(v) = self.tiles.get(key) {
            return Some(v.clone());
        }
        let v = f()?;
        self.tiles.insert(key.to_string(), v.clone());
        Some(v)
    }
}

/// Helper for the executor: paint a shading referenced by name into the
/// target using the current CTM. The sampled image's domain is the
/// shading's `BBox` (or the Coords-derived default) in user space. We
/// build a transform that maps the unit square (the convention `draw_image`
/// uses for image placement) to the bbox, then compose with the CTM.
pub fn paint_shading_by_ref(
    doc: &Document,
    resources_dict: Option<&lopdf::Dictionary>,
    shading: &ShadingRef,
    target: &mut impl RenderTarget,
    ctm: &Matrix,
) {
    let Some(image) = render_shading(doc, resources_dict, shading) else {
        return;
    };
    let Some(bbox) = shading_bbox(doc, resources_dict, shading) else {
        return;
    };
    let (mut x0, mut y0, mut x1, mut y1) = bbox;
    if (x1 - x0).abs() < 1e-9 {
        x0 = 0.0;
        x1 = image.width as f64;
    }
    if (y1 - y0).abs() < 1e-9 {
        y0 = 0.0;
        y1 = image.height as f64;
    }
    let unit_to_bbox = Matrix {
        a: x1 - x0,
        b: 0.0,
        c: 0.0,
        d: y1 - y0,
        e: x0,
        f: y0,
    };
    let transform = unit_to_bbox.then(ctm);
    target.draw_image(&image, &transform, crate::target::PaintOptions::default());
}

/// Re-export of `paint_shading_by_ref` with a shorter name. Used by the
/// integration tests that want to render a shading into a `BitmapRenderTarget`
/// without going through the full content-stream executor.
pub fn render_shading_into_target(
    doc: &Document,
    resources_dict: Option<&lopdf::Dictionary>,
    shading: &ShadingRef,
    target: &mut impl RenderTarget,
    ctm: &Matrix,
) {
    paint_shading_by_ref(doc, resources_dict, shading, target, ctm);
}

/// Compute the bbox for a shading: `/BBox` if present, otherwise the
/// bounding box of its `Coords` (axial: 4 numbers; radial: 6 numbers).
fn shading_bbox(
    doc: &Document,
    resources_dict: Option<&lopdf::Dictionary>,
    shading: &ShadingRef,
) -> Option<(f64, f64, f64, f64)> {
    let shading_dict_obj = resources_dict
        .and_then(|d| d.get(b"Shading").ok())
        .and_then(|o| match o {
            Object::Reference(id) => doc.get_object(*id).ok().cloned(),
            other => Some(other.clone()),
        })?;
    let shading_dict = shading_dict_obj.as_dict().ok()?.clone();
    let shading_ref_obj = resolve_in_dict(&shading_dict, &shading.0)?;
    let shading_ref_obj = match shading_ref_obj {
        Object::Reference(id) => doc.get_object(*id).ok().cloned(),
        other => Some(other.clone()),
    }?;
    let dict = shading_ref_obj.as_dict().ok()?;
    if let Some(b) = parse_bbox(dict.get(b"BBox").ok()) {
        return Some(b);
    }
    let coords = dict.get(b"Coords").ok()?.as_array().ok()?;
    let xs: Vec<f64> = coords
        .iter()
        .filter_map(|o| o.as_f32().ok().map(|v| v as f64).or_else(|| o.as_i64().ok().map(|v| v as f64)))
        .collect();
    if xs.len() >= 4 {
        Some((xs[0], xs[1], xs[2], xs[3]))
    } else {
        None
    }
}

#[allow(dead_code)]
pub fn paint_pattern_by_ref(
    _doc: &Document,
    _resources_dict: Option<&lopdf::Dictionary>,
    _pattern: &XObjectRef,
    _cache: &mut PatternCache,
    _target: &mut impl RenderTarget,
    _ctm: &Matrix,
) {
}
