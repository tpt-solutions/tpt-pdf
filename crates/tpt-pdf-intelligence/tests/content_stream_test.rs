use tpt_pdf_intelligence::content_stream::{parse_content_stream, PdfOperator, PropertyList};

fn ops(data: &[u8]) -> Vec<PdfOperator> {
    parse_content_stream(data)
        .expect("parse must not fail")
        .operators
}

fn shown_bytes(data: &[u8]) -> Vec<Vec<u8>> {
    ops(data)
        .into_iter()
        .filter_map(|op| match op {
            PdfOperator::ShowText(t) => Some(t.0),
            _ => None,
        })
        .collect()
}

#[test]
fn non_utf8_bytes_in_literal_strings_are_kept_raw() {
    // 0xE9 is 'é' in Latin-1/WinAnsi and is not valid UTF-8 on its own.
    let data = b"BT /F1 12 Tf (caf\xE9 \xFF\x80) Tj ET";
    assert_eq!(shown_bytes(data), vec![b"caf\xE9 \xFF\x80".to_vec()]);
}

#[test]
fn non_utf8_bytes_outside_strings_do_not_fail_the_page() {
    // A comment with high bytes and a stray high byte in an operator must not
    // abort parsing of the operators around them.
    let data = b"% comment \xFF\xFE\n1 0 0 rg 0 0 10 10 re f\n";
    let parsed = ops(data);
    assert!(parsed
        .iter()
        .any(|op| matches!(op, PdfOperator::Rectangle(..))));
    assert!(parsed.iter().any(|op| matches!(op, PdfOperator::Fill(_))));
}

#[test]
fn octal_escapes_decode_to_bytes() {
    // \351 is 0xE9, \101 is 'A', \0 is NUL, and only the low byte of an
    // overflowing octal value is kept (\777 -> 0xFF).
    let data = br"(\351\101\0\777) Tj";
    let mut parsed = ops(data);
    let bytes = match parsed.pop() {
        Some(PdfOperator::ShowText(t)) => t.0,
        other => panic!("expected ShowText, got {other:?}"),
    };
    assert_eq!(bytes, vec![0xE9, b'A', 0x00, 0xFF]);
}

#[test]
fn octal_escape_takes_at_most_three_digits() {
    // \1012 is \101 followed by '2'.
    assert_eq!(shown_bytes(br"(\1012) Tj"), vec![b"A2".to_vec()]);
}

#[test]
fn named_and_control_escapes_decode() {
    let data = br"(\n\r\t\b\f\(\)\\) Tj";
    assert_eq!(
        shown_bytes(data),
        vec![vec![b'\n', b'\r', b'\t', 0x08, 0x0C, b'(', b')', b'\\']]
    );
}

#[test]
fn unknown_escape_drops_the_backslash() {
    assert_eq!(shown_bytes(br"(\q\,) Tj"), vec![b"q,".to_vec()]);
}

#[test]
fn escaped_line_breaks_are_skipped() {
    // Backslash-CR, backslash-CRLF and backslash-LF are line continuations.
    assert_eq!(
        shown_bytes(b"(ab\\\rcd\\\r\nef\\\ngh) Tj"),
        vec![b"abcdefgh".to_vec()]
    );
}

#[test]
fn balanced_nested_parentheses_are_literal() {
    assert_eq!(shown_bytes(b"((x)(y)) Tj"), vec![b"(x)(y)".to_vec()]);
}

#[test]
fn hex_string_ignores_whitespace_and_pads_odd_digit() {
    assert_eq!(shown_bytes(b"<4 1 42 > Tj"), vec![vec![0x41, 0x42]]);
    assert_eq!(shown_bytes(b"<ABC> Tj"), vec![vec![0xAB, 0xC0]]);
}

#[test]
fn bdc_keeps_property_list_name() {
    let parsed = ops(b"/OC /LayerA BDC EMC");
    match &parsed[0] {
        PdfOperator::BeginMarkedContentWithProperties(tag, PropertyList::Name(name)) => {
            assert_eq!(tag.0, "OC");
            assert_eq!(name, "LayerA");
        }
        other => panic!("unexpected operator {other:?}"),
    }
}

#[test]
fn bdc_keeps_inline_dictionary_body() {
    let parsed = ops(b"/Span << /ActualText (x) >> BDC EMC");
    match &parsed[0] {
        PdfOperator::BeginMarkedContentWithProperties(tag, PropertyList::Inline(body)) => {
            assert_eq!(tag.0, "Span");
            assert!(body.contains("/ActualText"), "body was {body:?}");
        }
        other => panic!("unexpected operator {other:?}"),
    }
}

#[test]
fn name_hash_escapes_are_resolved() {
    let parsed = ops(b"/OC /Layer#20A BDC EMC");
    match &parsed[0] {
        PdfOperator::BeginMarkedContentWithProperties(_, PropertyList::Name(name)) => {
            assert_eq!(name, "Layer A");
        }
        other => panic!("unexpected operator {other:?}"),
    }
}
