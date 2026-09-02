pub enum EncryptionVersion {
    V1,
    V2,
    V4,
    V5,
}

pub struct Encryption {
    pub version: EncryptionVersion,
    pub revision: u16,
    pub key_length: u16,
    pub owner_password: Vec<u8>,
    pub user_password: Vec<u8>,
    pub permissions: u32,
    pub encrypt_metadata: bool,
    pub document_id: Vec<u8>,
}

impl Encryption {
    pub fn new(revision: u16, key_length: u16, password: &str, permissions: u32) -> Self {
        let version = match revision {
            2 => EncryptionVersion::V2,
            3 => EncryptionVersion::V2,
            4 => EncryptionVersion::V4,
            5 => EncryptionVersion::V5,
            _ => EncryptionVersion::V2,
        };
        let padded = pad_password(password);
        let user_password = padded.clone();
        let owner_password = compute_owner_password(&padded);
        Self {
            version,
            revision,
            key_length,
            owner_password,
            user_password,
            permissions,
            encrypt_metadata: true,
            document_id: vec![0; 16],
        }
    }
}

pub fn decrypt_document(doc: &mut crate::PdfDocument, password: &str) -> crate::PdfResult<()> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
    let encrypt_obj = inner
        .trailer
        .get(b"Encrypt")
        .map_err(|e| crate::PdfError::Parse(format!("No /Encrypt in trailer: {}", e)))?;
    let encrypt_ref = encrypt_obj
        .as_reference()
        .map_err(|e| crate::PdfError::Parse(format!("Invalid /Encrypt reference: {}", e)))?;
    let encrypt_dict = inner
        .get_object(encrypt_ref)
        .map_err(|e| crate::PdfError::Parse(format!("Failed to get /Encrypt object: {}", e)))?;
    let dict = encrypt_dict
        .as_dict()
        .map_err(|e| crate::PdfError::Parse(format!("/Encrypt is not a dict: {}", e)))?;
    let filter = dict
        .get(b"Filter")
        .ok()
        .and_then(|f| f.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned());
    if filter.as_deref() != Some("Standard") {
        return Err(crate::PdfError::Unsupported(
            "Only Standard security handler supported".into(),
        ));
    }
    let _v = dict
        .get(b"V")
        .ok()
        .and_then(|v| v.as_i64().ok())
        .unwrap_or(0) as u16;
    let revision = dict
        .get(b"R")
        .ok()
        .and_then(|r| r.as_i64().ok())
        .unwrap_or(0) as u16;
    let key_length = dict
        .get(b"Length")
        .ok()
        .and_then(|l| l.as_i64().ok())
        .unwrap_or(40) as u16;
    let owner_value = dict
        .get(b"O")
        .ok()
        .and_then(|o| o.as_str().ok())
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let _user_value = dict
        .get(b"U")
        .ok()
        .and_then(|u| u.as_str().ok())
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let permissions = dict
        .get(b"P")
        .ok()
        .and_then(|p| p.as_i64().ok())
        .unwrap_or(0) as u32;
    let id_entry = inner
        .trailer
        .get(b"ID")
        .map_err(|e| crate::PdfError::Parse(format!("No /ID in trailer: {}", e)))?;
    let id_array = id_entry
        .as_array()
        .map_err(|e| crate::PdfError::Parse(format!("/ID is not an array: {}", e)))?;
    let file_id = id_array
        .first()
        .and_then(|id| id.as_str().ok())
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let key = compute_encryption_key(
        password,
        &owner_value,
        permissions,
        &file_id,
        revision,
        key_length,
    )?;
    decrypt_document_inner(doc, &key, revision, _v)
}

pub fn encrypt_document(
    doc: &mut crate::PdfDocument,
    password: &str,
    permissions: u32,
) -> crate::PdfResult<()> {
    let revision = 2u16;
    let key_length = 40u16;
    let encryption = Encryption::new(revision, key_length, password, permissions);
    let key = compute_encryption_key(
        password,
        &encryption.owner_password,
        permissions,
        &encryption.document_id,
        revision,
        key_length,
    )?;
    encrypt_document_inner(doc, &key, revision)
}

fn compute_encryption_key(
    password: &str,
    owner_value: &[u8],
    permissions: u32,
    file_id: &[u8],
    revision: u16,
    key_length: u16,
) -> crate::PdfResult<Vec<u8>> {
    let mut padded = pad_password(password);
    if padded.len() > 32 {
        padded.truncate(32);
    } else {
        padded.resize(32, 0x28);
    }
    let mut data = padded;
    data.extend_from_slice(owner_value);
    data.extend_from_slice(&permissions.to_le_bytes());
    data.extend_from_slice(file_id);
    if revision >= 3 {
        data.extend_from_slice(&[0xFF; 4]);
        data.push(0x48);
        data.extend_from_slice(&[0xFF; 4]);
    }
    let hash = md5_hash(&data);
    let key_len = (key_length / 8) as usize;
    let mut key = hash[..key_len.min(16)].to_vec();
    if revision >= 3 {
        for _ in 0..50 {
            let key_slice = key[..key_len.min(16)].to_vec();
            key = rc4_encrypt(&key_slice, &key);
        }
    }
    Ok(key)
}

fn pad_password(password: &str) -> Vec<u8> {
    let mut padded = password.as_bytes().to_vec();
    if padded.len() > 32 {
        padded.truncate(32);
    } else {
        padded.resize(32, 0x28);
    }
    padded
}

fn compute_owner_password(user_password: &[u8]) -> Vec<u8> {
    let mut rc4_input = user_password.to_vec();
    if rc4_input.len() > 32 {
        rc4_input.truncate(32);
    } else {
        rc4_input.resize(32, 0x28);
    }
    let key = md5_hash(&rc4_input);
    let mut encrypted = rc4_encrypt(&key[..5], &rc4_input);
    encrypted.resize(32, 0);
    encrypted
}

fn md5_hash(data: &[u8]) -> [u8; 16] {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(data);
    let mut result = [0u8; 16];
    result.copy_from_slice(&hasher.finalize());
    result
}

fn rc4_encrypt(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = [0; 256];
    for i in 0..256 {
        s[i] = i as u8;
    }
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + s[i] as usize + key[i % key.len()] as usize) % 256;
        s.swap(i, j);
    }
    let mut i = 0usize;
    let mut j = 0usize;
    let mut result = data.to_vec();
    for byte in result.iter_mut() {
        i = (i + 1) % 256;
        j = (j + s[i] as usize) % 256;
        s.swap(i, j);
        *byte ^= s[(s[i] as usize + s[j] as usize) % 256];
    }
    result
}

fn decrypt_document_inner(
    doc: &mut crate::PdfDocument,
    key: &[u8],
    revision: u16,
    _v: u16,
) -> crate::PdfResult<()> {
    if revision <= 3 {
        decrypt_strings_rc4(doc, key)
    } else {
        decrypt_strings_aes(doc, key)
    }
}

fn encrypt_document_inner(
    doc: &mut crate::PdfDocument,
    key: &[u8],
    revision: u16,
) -> crate::PdfResult<()> {
    if revision <= 3 {
        encrypt_strings_rc4(doc, key)
    } else {
        encrypt_strings_aes(doc, key)
    }
}

fn decrypt_strings_rc4(doc: &mut crate::PdfDocument, key: &[u8]) -> crate::PdfResult<()> {
    let inner = match doc.inner.as_mut() {
        Some(d) => d,
        None => return Ok(()),
    };
    for obj in inner.objects.values_mut() {
        decrypt_object_rc4(obj, key);
    }
    Ok(())
}

fn encrypt_strings_rc4(doc: &mut crate::PdfDocument, key: &[u8]) -> crate::PdfResult<()> {
    let inner = match doc.inner.as_mut() {
        Some(d) => d,
        None => return Ok(()),
    };
    for obj in inner.objects.values_mut() {
        encrypt_object_rc4(obj, key);
    }
    Ok(())
}

fn decrypt_object_rc4(obj: &mut lopdf::Object, key: &[u8]) {
    match obj {
        lopdf::Object::String(ref mut data, ref mut format) => {
            let decrypted = rc4_encrypt(key, data);
            *data = decrypted;
            *format = lopdf::StringFormat::Literal;
        }
        lopdf::Object::Stream(ref mut stream) => {
            let decrypted = rc4_encrypt(key, &stream.content);
            stream.content = decrypted;
        }
        lopdf::Object::Array(arr) => {
            for item in arr.iter_mut() {
                decrypt_object_rc4(item, key);
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (_k, v) in dict.iter_mut() {
                decrypt_object_rc4(v, key);
            }
        }
        _ => {}
    }
}

fn encrypt_object_rc4(obj: &mut lopdf::Object, key: &[u8]) {
    match obj {
        lopdf::Object::String(ref mut data, _) => {
            let encrypted = rc4_encrypt(key, data);
            *data = encrypted;
        }
        lopdf::Object::Stream(ref mut stream) => {
            let encrypted = rc4_encrypt(key, &stream.content);
            stream.content = encrypted;
        }
        lopdf::Object::Array(arr) => {
            for item in arr.iter_mut() {
                encrypt_object_rc4(item, key);
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (_k, v) in dict.iter_mut() {
                encrypt_object_rc4(v, key);
            }
        }
        _ => {}
    }
}

fn decrypt_strings_aes(doc: &mut crate::PdfDocument, _key: &[u8]) -> crate::PdfResult<()> {
    let inner = match doc.inner.as_mut() {
        Some(d) => d,
        None => return Ok(()),
    };
    for obj in inner.objects.values_mut() {
        decrypt_object_aes(obj, _key);
    }
    Ok(())
}

fn encrypt_strings_aes(doc: &mut crate::PdfDocument, _key: &[u8]) -> crate::PdfResult<()> {
    let inner = match doc.inner.as_mut() {
        Some(d) => d,
        None => return Ok(()),
    };
    for obj in inner.objects.values_mut() {
        encrypt_object_aes(obj, _key);
    }
    Ok(())
}

fn decrypt_object_aes(obj: &mut lopdf::Object, _key: &[u8]) {
    match obj {
        lopdf::Object::String(ref mut data, _) => {
            let _decrypted = data.clone();
        }
        lopdf::Object::Stream(ref mut stream) => {
            let _decrypted = stream.content.clone();
        }
        lopdf::Object::Array(arr) => {
            for item in arr.iter_mut() {
                decrypt_object_aes(item, _key);
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (_k, v) in dict.iter_mut() {
                decrypt_object_aes(v, _key);
            }
        }
        _ => {}
    }
}

fn encrypt_object_aes(obj: &mut lopdf::Object, _key: &[u8]) {
    match obj {
        lopdf::Object::String(ref mut data, _) => {
            let _encrypted = data.clone();
        }
        lopdf::Object::Stream(ref mut stream) => {
            let _encrypted = stream.content.clone();
        }
        lopdf::Object::Array(arr) => {
            for item in arr.iter_mut() {
                encrypt_object_aes(item, _key);
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (_k, v) in dict.iter_mut() {
                encrypt_object_aes(v, _key);
            }
        }
        _ => {}
    }
}
