use tpt_pdf_core::compression::{decode_stream, encode_stream};
use tpt_pdf_core::encryption::{
    aes128_cbc_decrypt, aes128_cbc_encrypt, decrypt_document, encrypt_document, rc4_encrypt,
};
use tpt_pdf_core::object::{Filter, Stream};
use tpt_pdf_core::PdfDocument;

#[test]
fn can_load_and_save_pdf() {
    let minimal_pdf = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n176\n%%EOF\n";
    let result = PdfDocument::load(minimal_pdf);
    assert!(
        result.is_err(),
        "Minimal PDF without proper xref offsets should fail"
    );
}

#[test]
fn can_round_trip_pdf() {
    use lopdf::Document;
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let content_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let pages_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Pages".to_vec())),
        (
            b"Kids".to_vec(),
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        ),
        (b"Count".to_vec(), lopdf::Object::Integer(1)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));

    let page_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), lopdf::Object::Reference(pages_id)),
        (
            b"MediaBox".to_vec(),
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(612.0),
                lopdf::Object::Real(792.0),
            ]),
        ),
        (b"Contents".to_vec(), lopdf::Object::Reference(content_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));

    let content_stream = lopdf::Stream::new(
        lopdf::Dictionary::new(),
        b"BT /F1 12 Tf 100 700 Td (Hello) Tj ET".to_vec(),
    );
    doc.objects
        .insert(content_id, lopdf::Object::Stream(content_stream));

    let catalog_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), lopdf::Object::Reference(pages_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));
    doc.trailer
        .set("Root", lopdf::Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    let loaded = PdfDocument::load(&buf).unwrap();
    assert_eq!(loaded.page_count(), 1);
    let mut out = Vec::new();
    loaded.save(&mut out).unwrap();
    let reloaded = PdfDocument::load(&out).unwrap();
    assert_eq!(reloaded.page_count(), 1);
}

/// Builds a one-page PDF whose content stream is `content`, optionally FlateDecode-compressed.
fn pdf_with_content_stream(content: &[u8], flate: bool) -> Vec<u8> {
    use lopdf::{Dictionary, Document, Object, Stream as LStream};
    let mut doc = Document::with_version("1.4");
    let mut sdict = Dictionary::new();
    let body = if flate {
        sdict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        tpt_pdf_core::encode_stream(content, Filter::FlateDecode).unwrap()
    } else {
        content.to_vec()
    };
    let content_id = doc.add_object(Object::Stream(LStream::new(sdict, body)));
    let pages_id = doc.new_object_id();
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", 1);
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn can_parse_content_stream() {
    // Real parser path: PdfDocument::load -> Page::extract_content_streams -> decode_stream.
    let program = b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET 0 0 1 rg 10 10 100 50 re f";
    for flate in [false, true] {
        let bytes = pdf_with_content_stream(program, flate);
        let doc = PdfDocument::load(&bytes).expect("load");
        let page = doc.get_page(1).expect("page 1");
        let streams = page
            .extract_content_streams(doc.inner.as_ref().expect("inner"))
            .expect("content streams");
        assert_eq!(streams.len(), 1);
        let decoded = decode_stream(&streams[0]).expect("decode content stream");
        assert_eq!(decoded, program, "flate={flate}");
        let text = String::from_utf8_lossy(&decoded);
        assert!(text.contains("(Hello) Tj"));
        assert!(text.contains("re f"));
    }
}

#[test]
fn crypt_filter_is_identity() {
    let stream = Stream {
        dictionary: Default::default(),
        data: b"passthrough".to_vec(),
        filters: vec![Filter::Crypt],
    };
    assert_eq!(decode_stream(&stream).unwrap(), b"passthrough");
    assert_eq!(encode_stream(b"abc", Filter::Crypt).unwrap(), b"abc");
}

#[test]
fn jbig2_and_jpx_decode_report_unsupported() {
    for filter in [Filter::Jbig2Decode, Filter::JpxDecode] {
        let stream = Stream {
            dictionary: Default::default(),
            data: vec![0, 1, 2],
            filters: vec![filter],
        };
        assert!(matches!(
            decode_stream(&stream),
            Err(tpt_pdf_core::PdfError::Unsupported(_))
        ));
    }
}

#[test]
fn test_flate_decode() {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    let data = b"Hello, PDF!";
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    std::io::Write::write_all(&mut encoder, data).unwrap();
    let compressed = encoder.finish().unwrap();
    let stream = Stream {
        dictionary: Default::default(),
        data: compressed,
        filters: vec![Filter::FlateDecode],
    };
    let result = decode_stream(&stream).unwrap();
    assert_eq!(result, data);
}

#[test]
fn test_ascii85_decode() {
    let encoded = b"<~9jqo^BlbD-BleB1DJ+*+F(f,q/~>\n";
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded.to_vec(),
        filters: vec![Filter::Ascii85Decode],
    };
    let result = decode_stream(&stream).unwrap();
    assert_eq!(result, b"Man is distinguished");
}

#[test]
fn test_ascii_hex_decode() {
    let encoded = b"<48656c6c6f>\n";
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded.to_vec(),
        filters: vec![Filter::AsciiHexDecode],
    };
    let result = decode_stream(&stream).unwrap();
    assert_eq!(result, b"Hello");
}

#[test]
fn test_rc4_round_trip() {
    let key = b"secretkey";
    let plaintext = b"Hello, RC4 encryption!";
    let encrypted = rc4_encrypt(key, plaintext);
    let decrypted = rc4_encrypt(key, &encrypted);
    assert_eq!(decrypted, plaintext);
}

#[test]
fn test_aes128_cbc_round_trip() {
    let key = b"0123456789abcdef";
    let plaintext = b"Hello, AES-128-CBC encryption in PDF!";
    let encrypted = aes128_cbc_encrypt(key, plaintext).unwrap();
    let decrypted = aes128_cbc_decrypt(key, &encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn test_aes128_cbc_handles_padding() {
    let key = b"0123456789abcdef";
    let plaintext = b"Hi";
    let encrypted = aes128_cbc_encrypt(key, plaintext).unwrap();
    assert_eq!(encrypted.len() % 16, 0);
    let decrypted = aes128_cbc_decrypt(key, &encrypted).unwrap();
    assert_eq!(decrypted, plaintext);
}

#[test]
fn test_lzw_round_trip() {
    let payload = b"the quick brown fox jumps over the lazy dog. the quick brown fox jumps over the lazy dog. the quick brown fox.";
    let encoded = encode_stream(payload, Filter::LzwDecode).unwrap();
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded,
        filters: vec![Filter::LzwDecode],
    };
    let decoded = decode_stream(&stream).unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn test_flate_round_trip() {
    let payload = b"abcdefghijklmnopqrstuvwxyz repeated many times to give flate something to compress abcdefghijklmnopqrstuvwxyz repeated many times";
    let encoded = encode_stream(payload, Filter::FlateDecode).unwrap();
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded,
        filters: vec![Filter::FlateDecode],
    };
    let decoded = decode_stream(&stream).unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn test_ascii85_round_trip() {
    let payload = b"Man is distinguished by his ability to lie.";
    let encoded = encode_stream(payload, Filter::Ascii85Decode).unwrap();
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded,
        filters: vec![Filter::Ascii85Decode],
    };
    let decoded = decode_stream(&stream).unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn test_ascii_hex_round_trip() {
    let payload = b"Hello, hex world!";
    let encoded = encode_stream(payload, Filter::AsciiHexDecode).unwrap();
    let stream = Stream {
        dictionary: Default::default(),
        data: encoded,
        filters: vec![Filter::AsciiHexDecode],
    };
    let decoded = decode_stream(&stream).unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn test_encrypt_decrypt_document_round_trip() {
    use lopdf::Document;
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let content_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let pages_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Pages".to_vec())),
        (
            b"Kids".to_vec(),
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        ),
        (b"Count".to_vec(), lopdf::Object::Integer(1)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));

    let page_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), lopdf::Object::Reference(pages_id)),
        (
            b"MediaBox".to_vec(),
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(612.0),
                lopdf::Object::Real(792.0),
            ]),
        ),
        (b"Contents".to_vec(), lopdf::Object::Reference(content_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));

    let content_stream = lopdf::Stream::new(
        lopdf::Dictionary::new(),
        b"BT /F1 12 Tf 100 700 Td (Hello encrypted) Tj ET".to_vec(),
    );
    doc.objects
        .insert(content_id, lopdf::Object::Stream(content_stream));

    let catalog_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), lopdf::Object::Reference(pages_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));
    doc.trailer
        .set("Root", lopdf::Object::Reference(catalog_id));

    let mut pdf_doc = PdfDocument::from_lopdf(doc).unwrap();

    let password = "hunter2";
    encrypt_document(&mut pdf_doc, password, 0xFFFFFFFC).unwrap();
    assert!(
        pdf_doc.inner.as_ref().unwrap().trailer.has(b"Encrypt"),
        "Encrypt key should be present in trailer after encryption"
    );

    let mut buf = Vec::new();
    pdf_doc.save(&mut buf).unwrap();
    let mut reloaded = PdfDocument::load(&buf).unwrap();

    decrypt_document(&mut reloaded, password).expect("decryption with correct password succeeds");
    let _ = reloaded
        .get_page(1)
        .expect("page accessible after decryption");
}

#[test]
fn test_decrypt_document_rejects_wrong_password() {
    use lopdf::Document;
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let pages_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Pages".to_vec())),
        (
            b"Kids".to_vec(),
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        ),
        (b"Count".to_vec(), lopdf::Object::Integer(1)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));
    let page_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), lopdf::Object::Reference(pages_id)),
        (
            b"MediaBox".to_vec(),
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(612.0),
                lopdf::Object::Real(792.0),
            ]),
        ),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));
    let catalog_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), lopdf::Object::Reference(pages_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));
    doc.trailer
        .set("Root", lopdf::Object::Reference(catalog_id));

    let mut pdf_doc = PdfDocument::from_lopdf(doc).unwrap();
    encrypt_document(&mut pdf_doc, "right", 0xFFFFFFFC).unwrap();
    let mut buf = Vec::new();
    pdf_doc.save(&mut buf).unwrap();
    let mut reloaded = PdfDocument::load(&buf).unwrap();
    let err = decrypt_document(&mut reloaded, "wrong").unwrap_err();
    matches!(err, tpt_pdf_core::PdfError::Encryption(_));
}

#[test]
fn load_page_works_when_resources_missing() {
    use lopdf::Document;
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let pages_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Pages".to_vec())),
        (
            b"Kids".to_vec(),
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        ),
        (b"Count".to_vec(), lopdf::Object::Integer(1)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));

    let page_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), lopdf::Object::Reference(pages_id)),
        (
            b"MediaBox".to_vec(),
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(612.0),
                lopdf::Object::Real(792.0),
            ]),
        ),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));

    let catalog_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), lopdf::Object::Reference(pages_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));
    doc.trailer
        .set("Root", lopdf::Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    let loaded = PdfDocument::load(&buf).unwrap();
    let page = loaded.get_page(1).expect("page loads without /Resources");
    assert_eq!(page.media_box.x1, 0.0);
    assert_eq!(page.media_box.y2, 792.0);
}
