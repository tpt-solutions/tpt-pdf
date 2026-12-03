//! Minimal DER encoding and decoding for the CMS (RFC 5652) and X.509
//! structures used by PDF signatures.
//!
//! Only what tpt-pdf needs is implemented: encoding a detached
//! `SignedData` and certificate, and reading back enough of a CMS blob
//! and certificate to verify it. Indefinite lengths and high-tag-number
//! form are rejected.

use time::OffsetDateTime;

/// Object identifiers used by the signing code, as arc lists.
pub(crate) mod oid {
    pub const DATA: &[u32] = &[1, 2, 840, 113549, 1, 7, 1];
    pub const SIGNED_DATA: &[u32] = &[1, 2, 840, 113549, 1, 7, 2];
    pub const CONTENT_TYPE: &[u32] = &[1, 2, 840, 113549, 1, 9, 3];
    pub const MESSAGE_DIGEST: &[u32] = &[1, 2, 840, 113549, 1, 9, 4];
    pub const SIGNING_TIME: &[u32] = &[1, 2, 840, 113549, 1, 9, 5];
    /// 2.16.840.1.101.3.4.2.1 — id-sha256.
    pub const SHA256: &[u32] = &[2, 16, 840, 1, 101, 3, 4, 2, 1];
    /// 1.2.840.10045.4.3.2 — ecdsa-with-SHA256.
    pub const ECDSA_SHA256: &[u32] = &[1, 2, 840, 10045, 4, 3, 2];
    /// 1.2.840.10045.2.1 — id-ecPublicKey.
    pub const EC_PUBLIC_KEY: &[u32] = &[1, 2, 840, 10045, 2, 1];
    /// 1.2.840.10045.3.1.7 — prime256v1 (P-256).
    pub const PRIME256V1: &[u32] = &[1, 2, 840, 10045, 3, 1, 7];
    /// 2.5.4.3 — commonName.
    pub const COMMON_NAME: &[u32] = &[2, 5, 4, 3];
    /// 2.5.29.15 — keyUsage.
    pub const KEY_USAGE: &[u32] = &[2, 5, 29, 15];
}

const TAG_INTEGER: u8 = 0x02;
const TAG_BIT_STRING: u8 = 0x03;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_OID: u8 = 0x06;
const TAG_UTC_TIME: u8 = 0x17;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_SET: u8 = 0x31;

// ---------------------------------------------------------------- encoding

/// Encode one tag-length-value element.
pub(crate) fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    push_length(&mut out, content.len());
    out.extend_from_slice(content);
    out
}

fn push_length(out: &mut Vec<u8>, len: usize) {
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes = len.to_be_bytes();
        let first = bytes
            .iter()
            .position(|&b| b != 0)
            .unwrap_or(bytes.len() - 1);
        out.push(0x80 | (bytes.len() - first) as u8);
        out.extend_from_slice(&bytes[first..]);
    }
}

/// Concatenate already-encoded elements.
pub(crate) fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

pub(crate) fn sequence(parts: &[&[u8]]) -> Vec<u8> {
    tlv(TAG_SEQUENCE, &concat(parts))
}

pub(crate) fn set(parts: &[&[u8]]) -> Vec<u8> {
    tlv(TAG_SET, &concat(parts))
}

pub(crate) fn oid(arcs: &[u32]) -> Vec<u8> {
    tlv(TAG_OID, &encode_oid_content(arcs))
}

/// INTEGER holding a small non-negative value.
pub(crate) fn integer(value: u8) -> Vec<u8> {
    tlv(TAG_INTEGER, &[value])
}

/// INTEGER from an unsigned big-endian byte string (leading zeros stripped,
/// a zero byte prepended when the high bit is set).
pub(crate) fn integer_be(bytes: &[u8]) -> Vec<u8> {
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    let trimmed = &bytes[start..];
    let mut content = Vec::with_capacity(trimmed.len() + 1);
    if trimmed.is_empty() {
        content.push(0);
    } else {
        if trimmed[0] & 0x80 != 0 {
            content.push(0);
        }
        content.extend_from_slice(trimmed);
    }
    tlv(TAG_INTEGER, &content)
}

pub(crate) fn octet_string(bytes: &[u8]) -> Vec<u8> {
    tlv(TAG_OCTET_STRING, bytes)
}

/// BIT STRING with zero unused bits.
pub(crate) fn bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut content = Vec::with_capacity(bytes.len() + 1);
    content.push(0);
    content.extend_from_slice(bytes);
    tlv(TAG_BIT_STRING, &content)
}

pub(crate) fn utf8_string(value: &str) -> Vec<u8> {
    tlv(0x0C, value.as_bytes())
}

/// UTCTime (`YYMMDDHHMMSSZ`) for `dt`, truncated to whole seconds.
pub(crate) fn utc_time(dt: OffsetDateTime) -> Vec<u8> {
    let text = format!(
        "{:02}{:02}{:02}{:02}{:02}{:02}Z",
        dt.year().rem_euclid(100),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    tlv(TAG_UTC_TIME, text.as_bytes())
}

fn encode_oid_content(arcs: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    if arcs.len() < 2 {
        return out;
    }
    out.push((arcs[0] * 40 + arcs[1]) as u8);
    for &arc in &arcs[2..] {
        let mut groups = Vec::new();
        let mut value = arc;
        loop {
            groups.push((value & 0x7F) as u8);
            value >>= 7;
            if value == 0 {
                break;
            }
        }
        for (i, g) in groups.iter().rev().enumerate() {
            let more = i + 1 < groups.len();
            out.push(if more { g | 0x80 } else { *g });
        }
    }
    out
}

// ---------------------------------------------------------------- decoding

/// One decoded element. `raw` is the full encoding including tag and length;
/// `content` is the value bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tlv<'a> {
    pub tag: u8,
    pub raw: &'a [u8],
    pub content: &'a [u8],
}

/// Decode the first element of `input`, returning it and the bytes after it.
pub(crate) fn read_one(input: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let tag = *input.first()?;
    if tag & 0x1F == 0x1F {
        return None;
    }
    let first = *input.get(1)?;
    let (len, header) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7F) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for &b in input.get(2..2 + n)? {
            len = (len << 8) | b as usize;
        }
        (len, 2 + n)
    };
    let end = header.checked_add(len)?;
    let raw = input.get(..end)?;
    Some((
        Tlv {
            tag,
            raw,
            content: &raw[header..],
        },
        &input[end..],
    ))
}

/// Decode every element in `content` (the body of a SEQUENCE or SET).
pub(crate) fn children(content: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let mut out = Vec::new();
    let mut rest = content;
    while !rest.is_empty() {
        let (item, next) = read_one(rest)?;
        out.push(item);
        rest = next;
    }
    Some(out)
}

/// True when `item` is an OBJECT IDENTIFIER equal to `arcs`.
pub(crate) fn oid_matches(item: &Tlv<'_>, arcs: &[u32]) -> bool {
    item.tag == TAG_OID && item.content == encode_oid_content(arcs).as_slice()
}

/// Parse a UTCTime value (`YYMMDDHHMMSSZ`) into an offset date-time.
pub(crate) fn parse_utc_time(content: &[u8]) -> Option<OffsetDateTime> {
    let text = std::str::from_utf8(content).ok()?;
    if text.len() != 13 || !text.ends_with('Z') || !text[..12].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = |range: std::ops::Range<usize>| text[range].parse::<u32>().ok();
    let yy = num(0..2)?;
    let year = if yy < 50 { 2000 + yy } else { 1900 + yy } as i32;
    let month = time::Month::try_from(num(2..4)? as u8).ok()?;
    let date = time::Date::from_calendar_date(year, month, num(4..6)? as u8).ok()?;
    let time =
        time::Time::from_hms(num(6..8)? as u8, num(8..10)? as u8, num(10..12)? as u8).ok()?;
    Some(time::PrimitiveDateTime::new(date, time).assume_utc())
}

/// The fields of an X.509 certificate that signature checking needs.
#[derive(Debug, Clone)]
pub(crate) struct CertificateInfo {
    /// Full DER of the issuer Name.
    pub issuer_raw: Vec<u8>,
    /// Full DER of the serial number INTEGER.
    pub serial_raw: Vec<u8>,
    /// First commonName in the subject, if any.
    pub subject_cn: Option<String>,
    /// Uncompressed SEC1 point from the subjectPublicKeyInfo.
    pub public_point: Vec<u8>,
}

/// Parse a DER certificate far enough to get its issuer, serial, subject
/// common name and public key. Returns `None` when the structure is not
/// the expected X.509 shape.
pub(crate) fn parse_certificate(der_bytes: &[u8]) -> Option<CertificateInfo> {
    let (cert, _) = read_one(der_bytes)?;
    if cert.tag != TAG_SEQUENCE {
        return None;
    }
    let cert_parts = children(cert.content)?;
    let tbs = *cert_parts.first()?;
    if tbs.tag != TAG_SEQUENCE {
        return None;
    }
    let fields = children(tbs.content)?;
    // Optional [0] EXPLICIT version comes first when present.
    let base = if fields.first()?.tag == 0xA0 { 1 } else { 0 };
    let serial = fields.get(base)?;
    if serial.tag != TAG_INTEGER {
        return None;
    }
    let issuer = fields.get(base + 2)?;
    let subject = fields.get(base + 4)?;
    let spki = fields.get(base + 5)?;
    if issuer.tag != TAG_SEQUENCE || subject.tag != TAG_SEQUENCE || spki.tag != TAG_SEQUENCE {
        return None;
    }

    let mut subject_cn = None;
    for rdn in children(subject.content)? {
        if rdn.tag != TAG_SET {
            continue;
        }
        for atv in children(rdn.content)? {
            let parts = children(atv.content)?;
            if parts.len() == 2 && oid_matches(&parts[0], oid::COMMON_NAME) {
                subject_cn = Some(String::from_utf8_lossy(parts[1].content).into_owned());
            }
        }
    }

    let spki_parts = children(spki.content)?;
    let key_bits = spki_parts.get(1)?;
    if key_bits.tag != TAG_BIT_STRING || key_bits.content.first() != Some(&0) {
        return None;
    }

    Some(CertificateInfo {
        issuer_raw: issuer.raw.to_vec(),
        serial_raw: serial.raw.to_vec(),
        subject_cn,
        public_point: key_bits.content[1..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oid_encoding_matches_known_values() {
        // 1.2.840.113549.1.7.1 (id-data) is 06 09 2A 86 48 86 F7 0D 01 07 01.
        assert_eq!(
            oid(oid::DATA),
            vec![0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]
        );
        // 2.5.4.3 is 06 03 55 04 03.
        assert_eq!(oid(oid::COMMON_NAME), vec![0x06, 0x03, 0x55, 0x04, 0x03]);
    }

    #[test]
    fn long_form_lengths_round_trip() {
        let body = vec![0xAB; 300];
        let encoded = tlv(0x04, &body);
        assert_eq!(&encoded[..4], &[0x04, 0x82, 0x01, 0x2C]);
        let (item, rest) = read_one(&encoded).unwrap();
        assert_eq!(item.tag, 0x04);
        assert_eq!(item.content, body.as_slice());
        assert!(rest.is_empty());
    }

    #[test]
    fn integer_be_adds_sign_byte() {
        assert_eq!(integer_be(&[0x80]), vec![0x02, 0x02, 0x00, 0x80]);
        assert_eq!(integer_be(&[0x00, 0x05]), vec![0x02, 0x01, 0x05]);
    }

    #[test]
    fn utc_time_round_trips() {
        let date = time::Date::from_calendar_date(2026, time::Month::December, 2).unwrap();
        let clock = time::Time::from_hms(10, 20, 30).unwrap();
        let dt = time::PrimitiveDateTime::new(date, clock).assume_utc();
        let encoded = utc_time(dt);
        let (item, _) = read_one(&encoded).unwrap();
        assert_eq!(item.content, b"261202102030Z");
        assert_eq!(parse_utc_time(item.content), Some(dt));
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert!(read_one(&[0x30, 0x05, 0x00]).is_none());
        assert!(parse_certificate(&[0x30, 0x00]).is_none());
        assert!(parse_utc_time(b"not a date").is_none());
    }
}
