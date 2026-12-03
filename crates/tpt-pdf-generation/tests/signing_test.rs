use std::process::Command;

use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::{signature_status, DigitalSigner, PageBuilder, PdfBuilder, TextStyle};

fn signed_fixture(text: &str) -> (DigitalSigner, Vec<u8>) {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text(
        text,
        TextStyle {
            size: 12.0,
            ..Default::default()
        },
    );
    builder.add_page(page);
    let mut doc = builder.build().expect("build unsigned PDF");
    let signer = DigitalSigner::self_signed("CN=tpt-pdf Test Signer").expect("signer");
    signer
        .sign_with_byte_range(&mut doc)
        .expect("sign_with_byte_range");
    let bytes = signer.last_signed_pdf().expect("signed bytes");
    (signer, bytes)
}

/// Parse `/ByteRange [a b c d]` out of the signed file.
fn byte_range(bytes: &[u8]) -> [usize; 4] {
    let key = bytes
        .windows(b"/ByteRange".len())
        .position(|w| w == b"/ByteRange")
        .expect("/ByteRange present");
    let open = key + bytes[key..].iter().position(|&b| b == b'[').unwrap();
    let close = open + bytes[open..].iter().position(|&b| b == b']').unwrap();
    let text = std::str::from_utf8(&bytes[open + 1..close]).unwrap();
    let nums: Vec<usize> = text
        .split_whitespace()
        .map(|t| t.parse().unwrap())
        .collect();
    [nums[0], nums[1], nums[2], nums[3]]
}

/// The bytes the signature covers: everything outside the Contents gap.
fn covered_bytes(bytes: &[u8]) -> Vec<u8> {
    let [a, b, c, d] = byte_range(bytes);
    assert_eq!(a, 0, "first range starts at the beginning of the file");
    assert_eq!(c + d, bytes.len(), "second range runs to end of file");
    [&bytes[a..a + b], &bytes[c..c + d]].concat()
}

#[test]
fn signed_pdf_round_trips_through_signature_status() {
    let (_signer, bytes) = signed_fixture("signed content");
    let doc = PdfDocument::load(&bytes).expect("reload signed PDF");
    let reports = signature_status(&bytes, &doc).expect("status");
    assert_eq!(reports.len(), 1, "exactly one signature: {reports:?}");
    let report = &reports[0];
    assert!(report.digest_matches, "digest must match: {report:?}");
    assert!(report.integrity_ok, "integrity must hold: {report:?}");
    assert!(report.reason.is_none(), "no failure reason: {report:?}");
    assert_eq!(report.signer, "tpt-pdf Test Signer");
    assert!(report.signed_digest.is_some());
}

#[test]
fn verify_bytes_reports_valid_signature_with_timestamp() {
    let (signer, bytes) = signed_fixture("verify me");
    let doc = PdfDocument::load(&bytes).unwrap();
    let status = signer.verify_bytes(&bytes, &doc).expect("verify_bytes");
    assert!(status.is_valid);
    assert_eq!(status.signer, "tpt-pdf Test Signer");
    assert!(
        status.timestamp.is_some(),
        "signingTime is read from signedAttrs"
    );
    assert_eq!(status.certificate_chain.len(), 1);
    assert_eq!(status.certificate_chain[0].der, signer.certificate.der);
}

#[test]
fn tampering_with_signed_bytes_breaks_integrity() {
    let (_signer, mut bytes) = signed_fixture("tamper target");
    // Flip a byte inside the covered region (the page content, before the gap).
    let [_, gap_start, _, _] = byte_range(&bytes);
    let target = bytes[..gap_start]
        .windows(b"tamper".len())
        .position(|w| w == b"tamper")
        .expect("text present in covered bytes");
    bytes[target] = b'T';

    let doc = PdfDocument::load(&bytes).unwrap();
    let reports = signature_status(&bytes, &doc).unwrap();
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].digest_matches);
    assert!(!reports[0].integrity_ok);
    assert!(reports[0].reason.is_some());
}

#[test]
fn embedded_certificate_is_well_formed_x509() {
    let (signer, _bytes) = signed_fixture("cert check");
    let (rest, cert) = x509_parser::parse_x509_certificate(&signer.certificate.der)
        .expect("certificate parses as X.509");
    assert!(rest.is_empty(), "no trailing bytes after the certificate");
    assert_eq!(cert.tbs_certificate.version.0, 2, "X.509 v3");
    assert_eq!(cert.issuer(), cert.subject(), "self-signed");
    let cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|a| a.as_str().ok())
        .expect("subject CN");
    assert_eq!(cn, "tpt-pdf Test Signer");
    let public_key = cert.public_key();
    assert_eq!(public_key.subject_public_key.data.len(), 65);
    assert!(cert.validity().is_valid());
}

#[test]
fn openssl_cms_verify_accepts_detached_signature() {
    let Ok(version) = Command::new("openssl").arg("version").output() else {
        eprintln!("skipping: openssl CLI not found on PATH");
        return;
    };
    if !version.status.success() {
        eprintln!("skipping: openssl CLI not usable");
        return;
    }

    let (signer, bytes) = signed_fixture("openssl check");
    let dir = tempfile::tempdir().expect("temp dir");
    let content_path = dir.path().join("covered.bin");
    let cms_path = dir.path().join("signature.der");
    let cert_path = dir.path().join("signer.der");
    std::fs::write(&content_path, covered_bytes(&bytes)).unwrap();
    std::fs::write(&cms_path, signer.last_signature().expect("CMS")).unwrap();
    std::fs::write(&cert_path, &signer.certificate.der).unwrap();

    let cert_out = Command::new("openssl")
        .args(["x509", "-inform", "DER", "-noout", "-subject", "-in"])
        .arg(&cert_path)
        .output()
        .expect("run openssl x509");
    assert!(
        cert_out.status.success(),
        "openssl x509 rejected the certificate: {}",
        String::from_utf8_lossy(&cert_out.stderr)
    );

    // -noverify skips the trust chain (self-signed); the CMS signature and the
    // messageDigest over the detached content are still checked.
    let out_path = dir.path().join("verified.bin");
    let verify = Command::new("openssl")
        .args([
            "cms",
            "-verify",
            "-noverify",
            "-binary",
            "-inform",
            "DER",
            "-purpose",
            "any",
        ])
        .arg("-in")
        .arg(&cms_path)
        .arg("-content")
        .arg(&content_path)
        .arg("-out")
        .arg(&out_path)
        .output()
        .expect("run openssl cms");
    assert!(
        verify.status.success(),
        "openssl cms -verify failed: {}",
        String::from_utf8_lossy(&verify.stderr)
    );
}
