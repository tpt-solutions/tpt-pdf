//! Phase 5: minimal CFF (Compact Font Format) charstring interpreter.
//!
//! CFF is a stack-based font format used by PostScript Type 2, OpenType
//! (`.otf` with a CFF table), and many embedded PDF font programs. The
//! interpreter here is deliberately small: it understands enough operators
//! to extract glyph outlines (move-to / line-to / cubic-to) so the
//! existing `tiny-skia` path builder can fill them.
//!
//! The interpreter works in raw font units and applies the caller's
//! `glyph_to_device` matrix at the end. It does *not* handle the CFF2
//! variant, variable-axis operators, or hint substitution. It returns
//! `None` for a glyph that uses an operator we don't know about, so callers
//! can fall back to the system font.

use crate::executor::Matrix;

/// One segment of a glyph outline.
#[derive(Debug, Clone, Copy)]
pub enum OutlineSegment {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, Clone, Default)]
pub struct Outline {
    pub segments: Vec<OutlineSegment>,
}

pub fn interpret_cff_charstring(
    charstring: &[u8],
    glyph_to_device: &Matrix,
) -> Option<Outline> {
    let mut out = Outline::default();
    let mut stack: Vec<f32> = Vec::new();
    let mut i = 0;
    let mut last_x = 0.0_f32;
    let mut last_y = 0.0_f32;
    while i < charstring.len() {
        let b0 = charstring[i];
        i += 1;
        match b0 {
            32..=246 => {
                let v = (b0 as f32) - 139.0;
                stack.push(v);
            }
            247..=250 => {
                if i >= charstring.len() {
                    return None;
                }
                let b1 = charstring[i];
                i += 1;
                let v = (b0 as f32 - 247.0) * 256.0 + b1 as f32 + 108.0;
                stack.push(v);
            }
            251..=254 => {
                if i >= charstring.len() {
                    return None;
                }
                let b1 = charstring[i];
                i += 1;
                let v = -(b0 as f32 - 251.0) * 256.0 - b1 as f32 - 108.0;
                stack.push(v);
            }
            255 => {
                if i + 3 >= charstring.len() {
                    return None;
                }
                let b1 = charstring[i] as i16;
                let b2 = charstring[i + 1] as i16;
                let b3 = charstring[i + 2] as i16;
                let b4 = charstring[i + 3] as i16;
                i += 4;
                let raw = ((b1 as i32) << 24)
                    | (((b2 as i32) & 0xff) << 16)
                    | (((b3 as i32) & 0xff) << 8)
                    | ((b4 as i32) & 0xff);
                let v = (raw as f32) / 65536.0;
                stack.push(v);
            }
            0 => break,
            1 | 3 | 18 | 23 => {
                // hstem / vhstem / hstemhm / vstemhm: hint state, ignored.
                stack.clear();
            }
            4 => {
                let y = pop_num(&mut stack)?;
                last_y += y;
                out.segments.push(OutlineSegment::MoveTo(last_x, last_y));
                stack.clear();
            }
            5 => {
                while stack.len() >= 2 {
                    let dx = pop_num(&mut stack)?;
                    let dy = pop_num(&mut stack)?;
                    last_x += dx;
                    last_y += dy;
                    out.segments
                        .push(OutlineSegment::LineTo(last_x, last_y));
                }
                stack.clear();
            }
            6 => {
                let mut dy = 0.0_f32;
                while !stack.is_empty() {
                    if stack.len() % 2 == 1 {
                        dy = pop_num(&mut stack)?;
                    } else {
                        let dx = pop_num(&mut stack)?;
                        last_x += dx;
                        last_y += dy;
                        out.segments
                            .push(OutlineSegment::LineTo(last_x, last_y));
                    }
                }
                stack.clear();
            }
            7 => {
                let mut dx = 0.0_f32;
                while !stack.is_empty() {
                    if stack.len() % 2 == 1 {
                        dx = pop_num(&mut stack)?;
                    } else {
                        let dy = pop_num(&mut stack)?;
                        last_x += dx;
                        last_y += dy;
                        out.segments
                            .push(OutlineSegment::LineTo(last_x, last_y));
                    }
                }
                stack.clear();
            }
            8 => {
                while stack.len() >= 6 {
                    let dx1 = pop_num(&mut stack)?;
                    let dy1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let dx3 = pop_num(&mut stack)?;
                    let dy3 = pop_num(&mut stack)?;
                    let p1x = last_x + dx1;
                    let p1y = last_y + dy1;
                    let p2x = p1x + dx2;
                    let p2y = p1y + dy2;
                    let p3x = p2x + dx3;
                    let p3y = p2y + dy3;
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y));
                    last_x = p3x;
                    last_y = p3y;
                }
                stack.clear();
            }
            10 | 29 => {
                // callsubr / callgsubr: we don't model the subroutine table,
                // so conservatively abort to keep the fallback path honest.
                return None;
            }
            11 => return None,
            14 => {
                // endchar
                stack.clear();
                return finalize(out, glyph_to_device);
            }
            19 | 20 => {
                // hintmask / cntrmask: skip the mask bytes
                let have_mask = stack.len().is_multiple_of(2);
                stack.clear();
                if have_mask {
                    if i >= charstring.len() {
                        return None;
                    }
                    let n = (charstring[i] as usize).div_ceil(8);
                    i += 1 + n;
                }
            }
            21 => {
                let dx = pop_num(&mut stack)?;
                let dy = pop_num(&mut stack)?;
                last_x += dx;
                last_y += dy;
                out.segments.push(OutlineSegment::MoveTo(last_x, last_y));
                stack.clear();
            }
            22 => {
                let dx = pop_num(&mut stack)?;
                last_x += dx;
                out.segments.push(OutlineSegment::MoveTo(last_x, last_y));
                stack.clear();
            }
            24 => {
                let n_curves = (stack.len() as i32 - 2) / 6;
                for _ in 0..n_curves {
                    let dx1 = pop_num(&mut stack)?;
                    let dy1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let dx3 = pop_num(&mut stack)?;
                    let dy3 = pop_num(&mut stack)?;
                    let p1x = last_x + dx1;
                    let p1y = last_y + dy1;
                    let p2x = p1x + dx2;
                    let p2y = p1y + dy2;
                    let p3x = p2x + dx3;
                    let p3y = p2y + dy3;
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y));
                    last_x = p3x;
                    last_y = p3y;
                }
                let dx = pop_num(&mut stack)?;
                let dy = pop_num(&mut stack)?;
                last_x += dx;
                last_y += dy;
                out.segments
                    .push(OutlineSegment::LineTo(last_x, last_y));
                stack.clear();
            }
            25 => {
                let n_lines = (stack.len() as i32 - 6) / 2;
                for _ in 0..n_lines {
                    let dx = pop_num(&mut stack)?;
                    let dy = pop_num(&mut stack)?;
                    last_x += dx;
                    last_y += dy;
                    out.segments
                        .push(OutlineSegment::LineTo(last_x, last_y));
                }
                let dx1 = pop_num(&mut stack)?;
                let dy1 = pop_num(&mut stack)?;
                let dx2 = pop_num(&mut stack)?;
                let dy2 = pop_num(&mut stack)?;
                let dx3 = pop_num(&mut stack)?;
                let dy3 = pop_num(&mut stack)?;
                let p1x = last_x + dx1;
                let p1y = last_y + dy1;
                let p2x = p1x + dx2;
                let p2y = p1y + dy2;
                let p3x = p2x + dx3;
                let p3y = p2y + dy3;
                out.segments
                    .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y));
                last_x = p3x;
                last_y = p3y;
                stack.clear();
            }
            26 => {
                let mut dx = 0.0_f32;
                if stack.len() % 4 == 1 {
                    dx = pop_num(&mut stack)?;
                }
                while stack.len() >= 4 {
                    let dy1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let dy3 = pop_num(&mut stack)?;
                    let p1x = last_x + dx;
                    let p1y = last_y + dy1;
                    let p2x = p1x + dx2;
                    let p2y = p1y + dy2;
                    let p3x = p2x;
                    let p3y = p2y + dy3;
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y));
                    last_x = p3x;
                    last_y = p3y;
                    dx = 0.0;
                }
                stack.clear();
            }
            27 => {
                let mut dy = 0.0_f32;
                if stack.len() % 4 == 1 {
                    dy = pop_num(&mut stack)?;
                }
                while stack.len() >= 4 {
                    let dx1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let dx3 = pop_num(&mut stack)?;
                    let p1x = last_x + dx1;
                    let p1y = last_y + dy;
                    let p2x = p1x + dx2;
                    let p2y = p1y + dy2;
                    let p3x = p2x + dx3;
                    let p3y = p2y;
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y));
                    last_x = p3x;
                    last_y = p3y;
                    dy = 0.0;
                }
                stack.clear();
            }
            30 => {
                let mut dy = 0.0_f32;
                if stack.len() % 4 == 1 {
                    dy = pop_num(&mut stack)?;
                }
                let n = stack.len() / 4;
                for k in 0..n {
                    let dx1 = pop_num(&mut stack)?;
                    let dy1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let ddx = pop_num(&mut stack)?;
                    let ddy = pop_num(&mut stack)?;
                    let p1x = last_x + dx1;
                    let p1y = last_y + dy;
                    let p2x = p1x + dx2;
                    let p2y = p1y + dy1;
                    let p3x = p2x + ddx;
                    let p3y = p2y + dy2;
                    let p3y_final = if k + 1 == n { p3y + ddy } else { p3y };
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x, p3y_final));
                    last_x = p3x;
                    last_y = p3y_final;
                    dy = ddy;
                }
                stack.clear();
            }
            31 => {
                let mut dx = 0.0_f32;
                if stack.len() % 4 == 1 {
                    dx = pop_num(&mut stack)?;
                }
                let n = stack.len() / 4;
                for k in 0..n {
                    let dx1 = pop_num(&mut stack)?;
                    let dy1 = pop_num(&mut stack)?;
                    let dx2 = pop_num(&mut stack)?;
                    let dy2 = pop_num(&mut stack)?;
                    let ddx = pop_num(&mut stack)?;
                    let ddy = pop_num(&mut stack)?;
                    let p1x = last_x + dx;
                    let p1y = last_y + dy1;
                    let p2x = p1x + dx1;
                    let p2y = p1y + dy2;
                    let p3x = p2x + dx2;
                    let p3y = p2y + ddy;
                    let p3x_final = if k + 1 == n { p3x + ddx } else { p3x };
                    out.segments
                        .push(OutlineSegment::CubicTo(p1x, p1y, p2x, p2y, p3x_final, p3y));
                    last_x = p3x_final;
                    last_y = p3y;
                    dx = ddx;
                }
                stack.clear();
            }
            12 => {
                if i >= charstring.len() {
                    return None;
                }
                // Two-byte operator: we don't model any CFF2 operators.
                return None;
            }
            28 => {
                if i + 1 >= charstring.len() {
                    return None;
                }
                let b1 = charstring[i] as i16;
                let b2 = charstring[i + 1] as i16;
                i += 2;
                let v = (b1 << 8) | (b2 & 0xff);
                stack.push(v as f32);
            }
            _ => return None,
        }
    }
    finalize(out, glyph_to_device)
}

fn finalize(out: Outline, glyph_to_device: &Matrix) -> Option<Outline> {
    let mut final_out = Outline::default();
    for seg in out.segments {
        final_out.segments.push(match seg {
            OutlineSegment::MoveTo(x, y) => {
                let (dx, dy) = glyph_to_device.apply(x as f64, y as f64);
                OutlineSegment::MoveTo(dx as f32, dy as f32)
            }
            OutlineSegment::LineTo(x, y) => {
                let (dx, dy) = glyph_to_device.apply(x as f64, y as f64);
                OutlineSegment::LineTo(dx as f32, dy as f32)
            }
            OutlineSegment::CubicTo(x1, y1, x2, y2, x3, y3) => {
                let (dx1, dy1) = glyph_to_device.apply(x1 as f64, y1 as f64);
                let (dx2, dy2) = glyph_to_device.apply(x2 as f64, y2 as f64);
                let (dx3, dy3) = glyph_to_device.apply(x3 as f64, y3 as f64);
                OutlineSegment::CubicTo(
                    dx1 as f32, dy1 as f32, dx2 as f32, dy2 as f32, dx3 as f32, dy3 as f32,
                )
            }
            OutlineSegment::Close => OutlineSegment::Close,
        });
    }
    Some(final_out)
}

fn pop_num(stack: &mut Vec<f32>) -> Option<f32> {
    stack.pop()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_charstring_returns_empty_outline() {
        let out = interpret_cff_charstring(&[], &Matrix::IDENTITY);
        assert!(out.is_some());
        assert!(out.unwrap().segments.is_empty());
    }

    #[test]
    fn moveto_then_rlineto_produces_segments() {
        // 10 20 rmoveto, 30 0 rlineto, endchar
        let mut cs = vec![];
        cs.push(149); // 10
        cs.push(159); // 20
        cs.push(21); // rmoveto
        cs.push(169); // 30
        cs.push(139); // 0
        cs.push(5); // rlineto
        cs.push(14); // endchar
        let out = interpret_cff_charstring(&cs, &Matrix::IDENTITY).expect("interp");
        assert_eq!(out.segments.len(), 2);
        matches!(out.segments[0], OutlineSegment::MoveTo(_, _));
        matches!(out.segments[1], OutlineSegment::LineTo(_, _));
    }

    #[test]
    fn rrcurveto_produces_a_cubic_segment() {
        // Six numbers then rrcurveto (op 8), then endchar.
        let mut cs = vec![];
        for &v in &[10.0_f32, 0.0, 5.0, 5.0, 0.0, 10.0] {
            // Encode small integers via b0 in 32..246 range.
            if v >= 0.0 {
                cs.push((139.0 + v) as u8);
            } else {
                cs.push((139.0 + v) as u8);
            }
        }
        cs.push(8); // rrcurveto
        cs.push(14); // endchar
        let out = interpret_cff_charstring(&cs, &Matrix::IDENTITY).expect("interp");
        assert_eq!(out.segments.len(), 1);
        assert!(matches!(out.segments[0], OutlineSegment::CubicTo(..)));
    }
}
