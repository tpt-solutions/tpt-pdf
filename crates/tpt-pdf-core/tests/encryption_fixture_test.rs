//! Decrypts externally generated (pypdf) fixtures covering RC4-40 (R2),
//! RC4-128 (R3), AESV2 (R4) and AESV3 (R5 and R6). Each page content stream
//! contains "ENC-<name>" in plaintext, which is what we check after decryption.

use tpt_pdf_core::encryption::decrypt_document;
use tpt_pdf_core::PdfDocument;

fn load_fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// Content stream bytes of the first page, read straight from the lopdf inner document.
fn first_page_content(doc: &PdfDocument) -> Vec<u8> {
    let inner = doc.inner.as_ref().expect("inner document");
    let pages = inner.get_pages();
    let (_, page_id) = pages.iter().next().expect("one page");
    let page = inner.get_dictionary(*page_id).expect("page dict");
    let contents = page.get(b"Contents").expect("contents");
    let id = contents.as_reference().expect("contents reference");
    inner
        .get_object(id)
        .and_then(|o| o.as_stream().cloned())
        .expect("content stream")
        .content
}

fn assert_decrypts(name: &str, expected: &str) {
    let bytes = load_fixture(name);
    let mut doc = PdfDocument::load(&bytes).unwrap_or_else(|e| panic!("load {name}: {e:?}"));
    decrypt_document(&mut doc, "user123").unwrap_or_else(|e| panic!("decrypt {name}: {e:?}"));
    let content = first_page_content(&doc);
    let text = String::from_utf8_lossy(&content);
    assert!(
        text.contains(expected),
        "{name}: expected plaintext {expected:?} in content, got {text:?}"
    );
}

#[test]
fn rc4_40_r2_decrypts() {
    assert_decrypts("rc4_40.pdf", "ENC-rc4_40");
}

#[test]
fn rc4_128_r3_decrypts() {
    assert_decrypts("rc4_128.pdf", "ENC-rc4_128");
}

#[test]
fn aesv2_128_r4_decrypts() {
    assert_decrypts("aesv2_128.pdf", "ENC-aesv2_128");
}

#[test]
fn aesv3_r5_decrypts() {
    assert_decrypts("aesv3_r5.pdf", "ENC-aesv3_r5");
}

#[test]
fn aesv3_r6_decrypts() {
    assert_decrypts("aesv3_r6.pdf", "ENC-aesv3_r6");
}

#[test]
fn wrong_password_is_rejected_for_every_revision() {
    for name in [
        "rc4_40.pdf",
        "rc4_128.pdf",
        "aesv2_128.pdf",
        "aesv3_r5.pdf",
        "aesv3_r6.pdf",
    ] {
        let bytes = load_fixture(name);
        let mut doc = PdfDocument::load(&bytes).expect("load");
        let err = decrypt_document(&mut doc, "not-the-password")
            .expect_err("wrong password must fail");
        assert!(
            format!("{err:?}").contains("Invalid password"),
            "{name}: unexpected error {err:?}"
        );
    }
}

#[test]
fn owner_password_also_decrypts() {
    // Owner password for every fixture is "owner456" (see the generator).
    for (name, expected) in [
        ("rc4_40.pdf", "ENC-rc4_40"),
        ("rc4_128.pdf", "ENC-rc4_128"),
        ("aesv2_128.pdf", "ENC-aesv2_128"),
        ("aesv3_r5.pdf", "ENC-aesv3_r5"),
        ("aesv3_r6.pdf", "ENC-aesv3_r6"),
    ] {
        let bytes = load_fixture(name);
        let mut doc = PdfDocument::load(&bytes).expect("load");
        decrypt_document(&mut doc, "owner456").unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let text = String::from_utf8_lossy(&first_page_content(&doc)).into_owned();
        assert!(text.contains(expected), "{name}: got {text:?}");
    }
}
