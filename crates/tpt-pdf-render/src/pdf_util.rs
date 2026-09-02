//! Small helpers for pulling typed values out of raw `PdfObject`/`Dictionary`
//! data, shared by the color space and function parsers.

use crate::{PdfError, PdfResult};
use tpt_pdf_core::object::{Dictionary, PdfObject};

pub fn as_f64(obj: &PdfObject) -> PdfResult<f64> {
    match obj {
        PdfObject::Integer(i) => Ok(*i as f64),
        PdfObject::Real(r) => Ok(*r),
        _ => Err(PdfError::Parse("expected a numeric PDF object".into())),
    }
}

pub fn as_i64(obj: &PdfObject) -> PdfResult<i64> {
    match obj {
        PdfObject::Integer(i) => Ok(*i),
        PdfObject::Real(r) => Ok(*r as i64),
        _ => Err(PdfError::Parse("expected an integer PDF object".into())),
    }
}

pub fn require<'a>(dict: &'a Dictionary, key: &str) -> PdfResult<&'a PdfObject> {
    dict.0
        .get(key)
        .ok_or_else(|| PdfError::Parse(format!("missing required key '{}'", key)))
}

pub fn get_number(dict: &Dictionary, key: &str) -> PdfResult<f64> {
    as_f64(require(dict, key)?)
}

pub fn get_int(dict: &Dictionary, key: &str) -> PdfResult<i64> {
    as_i64(require(dict, key)?)
}

pub fn get_int_opt(dict: &Dictionary, key: &str) -> Option<i64> {
    dict.0.get(key).and_then(|o| as_i64(o).ok())
}

pub fn get_number_array(obj: &PdfObject) -> PdfResult<Vec<f64>> {
    match obj {
        PdfObject::Array(items) => items.iter().map(as_f64).collect(),
        _ => Err(PdfError::Parse("expected a numeric array".into())),
    }
}

pub fn get_int_array(dict: &Dictionary, key: &str) -> PdfResult<Vec<i64>> {
    match require(dict, key)? {
        PdfObject::Array(items) => items.iter().map(as_i64).collect(),
        _ => Err(PdfError::Parse(format!("'{}' must be an array", key))),
    }
}

fn pairs_from_numbers(key: &str, nums: Vec<f64>) -> PdfResult<Vec<[f64; 2]>> {
    if nums.len() % 2 != 0 {
        return Err(PdfError::Parse(format!(
            "'{}' must have an even number of elements",
            key
        )));
    }
    Ok(nums.chunks(2).map(|c| [c[0], c[1]]).collect())
}

pub fn get_pairs(dict: &Dictionary, key: &str) -> PdfResult<Vec<[f64; 2]>> {
    let nums = get_number_array(require(dict, key)?)?;
    pairs_from_numbers(key, nums)
}

pub fn get_pairs_opt(dict: &Dictionary, key: &str) -> PdfResult<Option<Vec<[f64; 2]>>> {
    match dict.0.get(key) {
        Some(obj) => Ok(Some(pairs_from_numbers(key, get_number_array(obj)?)?)),
        None => Ok(None),
    }
}

pub fn get_numbers_opt(dict: &Dictionary, key: &str) -> PdfResult<Option<Vec<f64>>> {
    match dict.0.get(key) {
        Some(obj) => Ok(Some(get_number_array(obj)?)),
        None => Ok(None),
    }
}

pub fn get_triplet(dict: &Dictionary, key: &str) -> Option<[f64; 3]> {
    let obj = dict.0.get(key)?;
    let nums = get_number_array(obj).ok()?;
    if nums.len() != 3 {
        return None;
    }
    Some([nums[0], nums[1], nums[2]])
}

pub fn get_quad(dict: &Dictionary, key: &str) -> Option<[f64; 4]> {
    let obj = dict.0.get(key)?;
    let nums = get_number_array(obj).ok()?;
    if nums.len() != 4 {
        return None;
    }
    Some([nums[0], nums[1], nums[2], nums[3]])
}

/// Clamps `x` into `[lo, hi]`, tolerating an inverted range.
pub fn clamp2(x: f64, lo: f64, hi: f64) -> f64 {
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    x.clamp(lo, hi)
}

/// Linear interpolation of `x` from `[xmin, xmax]` into `[ymin, ymax]`,
/// per the `Interpolate` function defined in ISO 32000-1 7.10.3.
pub fn interpolate(x: f64, xmin: f64, xmax: f64, ymin: f64, ymax: f64) -> f64 {
    if (xmax - xmin).abs() < f64::EPSILON {
        return ymin;
    }
    ymin + (x - xmin) * (ymax - ymin) / (xmax - xmin)
}
