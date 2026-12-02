#![allow(deprecated)] // aes/md-5 still expose generic-array 0.14 `GenericArray`; migrate with the aes upgrade.

//! Standard security handler: key derivation, RC4 / AES string and stream
//! decryption, and a minimal RC4 writer used by [`encrypt_document`].
//!
//! Supported on the read side:
//! - R2/R3 (RC4, 40-128 bit keys), per ISO 32000-1 Algorithm 2 / 4 / 5 / 6 / 7
//! - R4 with `/CFM /V2` (RC4) or `/CFM /AESV2` (AES-128, per-object key)
//! - R5 and R6 with `/CFM /AESV3` (AES-256, file key from `/UE` or `/OE`;
//!   R6 uses the ISO 32000-2 Algorithm 2.B hash)
//!
//! Each unencrypted-by-spec object (the `/Encrypt` dictionary itself and
//! cross-reference streams) is left untouched. Errors in AES decryption are
//! returned as [`crate::PdfError`] instead of being silently replaced by
//! empty data.
//!
//! The writer ([`encrypt_document`]) only produces RC4-40 (revision 2).

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::{Aes128, Aes256};
use sha2::{Digest, Sha256, Sha384, Sha512};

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
        let padded_user = pad_password(password.as_bytes());
        let owner_password = compute_owner_password(&padded_user);
        let user_password = padded_user;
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

/// Method used for strings or streams, from `/V` and the crypt filters.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CryptMethod {
    Identity,
    Rc4,
    AesV2,
    AesV3,
}

/// Everything parsed out of the `/Encrypt` dictionary that decryption needs.
struct SecurityParams {
    revision: u16,
    /// Length of the file key in bytes.
    key_len: usize,
    owner: Vec<u8>,
    user: Vec<u8>,
    owner_enc: Vec<u8>,
    user_enc: Vec<u8>,
    permissions: u32,
    file_id: Vec<u8>,
    encrypt_metadata: bool,
    str_method: CryptMethod,
    stm_method: CryptMethod,
}

pub fn decrypt_document(doc: &mut crate::PdfDocument, password: &str) -> crate::PdfResult<()> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
    let encrypt_ref = inner
        .trailer
        .get(b"Encrypt")
        .map_err(|e| crate::PdfError::Parse(format!("No /Encrypt in trailer: {}", e)))?
        .as_reference()
        .map_err(|e| crate::PdfError::Parse(format!("Invalid /Encrypt reference: {}", e)))?;
    let encrypt_obj = inner
        .get_object(encrypt_ref)
        .map_err(|e| crate::PdfError::Parse(format!("Failed to get /Encrypt object: {}", e)))?;
    let dict = encrypt_obj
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

    let v = int_entry(dict, b"V").unwrap_or(0);
    let revision = int_entry(dict, b"R").unwrap_or(0) as u16;
    if !(2..=6).contains(&revision) {
        return Err(crate::PdfError::Unsupported(format!(
            "Standard security handler revision {} is not supported",
            revision
        )));
    }
    let params = read_security_params(inner, dict, v, revision)?;

    let password = password.as_bytes();
    let file_key = if revision <= 4 {
        legacy_file_key_for_password(password, &params)?
    } else {
        aesv3_file_key_for_password(password, &params)?
    };

    let inner = doc.inner.as_mut().expect("inner checked above");
    decrypt_objects(inner, encrypt_ref, &file_key, &params)?;
    // lopdf does not expand object streams in encrypted files (their contents
    // were unreadable at load time), so the objects they hold, including the
    // catalog and page tree in many files, are expanded here.
    expand_object_streams(inner);
    doc.rebuild_structure()
}

/// Add every object held in a decrypted object stream to the document. An
/// object already present under the same id is kept.
fn expand_object_streams(inner: &mut lopdf::Document) {
    let mut members = Vec::new();
    for object in inner.objects.values_mut() {
        let Ok(stream) = object.as_stream_mut() else {
            continue;
        };
        if !stream.dict.has_type(b"ObjStm") {
            continue;
        }
        if let Ok(obj_stream) = lopdf::ObjectStream::new(stream) {
            members.extend(obj_stream.objects);
        }
    }
    for (id, object) in members {
        inner.objects.entry(id).or_insert(object);
    }
}

fn int_entry(dict: &lopdf::Dictionary, key: &[u8]) -> Option<i64> {
    dict.get(key).ok().and_then(|o| o.as_i64().ok())
}

fn bytes_entry(dict: &lopdf::Dictionary, key: &[u8]) -> Vec<u8> {
    dict.get(key)
        .ok()
        .and_then(|o| o.as_str().ok())
        .map(|s| s.to_vec())
        .unwrap_or_default()
}

fn read_security_params(
    inner: &lopdf::Document,
    dict: &lopdf::Dictionary,
    v: i64,
    revision: u16,
) -> crate::PdfResult<SecurityParams> {
    let id_array = inner
        .trailer
        .get(b"ID")
        .map_err(|e| crate::PdfError::Parse(format!("No /ID in trailer: {}", e)))?
        .as_array()
        .map_err(|e| crate::PdfError::Parse(format!("/ID is not an array: {}", e)))?;
    let file_id = id_array
        .first()
        .and_then(|id| id.as_str().ok())
        .map(|s| s.to_vec())
        .unwrap_or_default();

    let encrypt_metadata = dict
        .get(b"EncryptMetadata")
        .ok()
        .and_then(|m| m.as_bool().ok())
        .unwrap_or(true);

    // Crypt filters (V4 and later). Without /CF, streams and strings are
    // Identity per the spec unless V < 4, where RC4 is implied.
    let (str_method, stm_method, cf_length) = if v >= 4 {
        let cf = dict.get(b"CF").ok().and_then(|o| o.as_dict().ok());
        let stm_name = filter_name(dict, b"StmF");
        let str_name = filter_name(dict, b"StrF");
        let cf_length = cf.and_then(|cf| {
            [stm_name.as_str(), str_name.as_str()]
                .iter()
                .find(|n| **n != "Identity")
                .and_then(|n| cf.get(n.as_bytes()).ok())
                .and_then(|f| f.as_dict().ok())
                .and_then(|f| int_entry(f, b"Length"))
        });
        let method_of = |name: &str| -> crate::PdfResult<CryptMethod> {
            if name == "Identity" {
                return Ok(CryptMethod::Identity);
            }
            let filter = cf
                .and_then(|cf| cf.get(name.as_bytes()).ok())
                .and_then(|f| f.as_dict().ok())
                .ok_or_else(|| {
                    crate::PdfError::Parse(format!("Crypt filter {} is missing from /CF", name))
                })?;
            let cfm = filter_name(filter, b"CFM");
            match cfm.as_str() {
                "None" => Ok(CryptMethod::Identity),
                "V2" => Ok(CryptMethod::Rc4),
                "AESV2" => Ok(CryptMethod::AesV2),
                "AESV3" => Ok(CryptMethod::AesV3),
                other => Err(crate::PdfError::Unsupported(format!(
                    "Crypt method {} is not supported",
                    other
                ))),
            }
        };
        (
            method_of(&str_name)?,
            method_of(&stm_name)?,
            cf_length,
        )
    } else {
        (CryptMethod::Rc4, CryptMethod::Rc4, None)
    };

    // File key length in bytes.
    let key_len = match revision {
        2 => 5,
        3 => (int_entry(dict, b"Length").unwrap_or(40) / 8) as usize,
        4 => match cf_length {
            // CF /Length is in bytes; a value >= 40 is clearly bits.
            Some(l) if l >= 40 => (l / 8) as usize,
            Some(l) => l as usize,
            None => match int_entry(dict, b"Length") {
                Some(bits) if bits >= 40 => (bits / 8) as usize,
                _ => {
                    if stm_method == CryptMethod::AesV2 || str_method == CryptMethod::AesV2 {
                        16
                    } else {
                        5
                    }
                }
            },
        },
        _ => 32,
    };
    let key_len = match revision {
        2 => 5,
        5 | 6 => 32,
        _ => key_len.clamp(5, 16),
    };

    Ok(SecurityParams {
        revision,
        key_len,
        owner: bytes_entry(dict, b"O"),
        user: bytes_entry(dict, b"U"),
        owner_enc: bytes_entry(dict, b"OE"),
        user_enc: bytes_entry(dict, b"UE"),
        permissions: int_entry(dict, b"P").unwrap_or(0) as u32,
        file_id,
        encrypt_metadata,
        str_method,
        stm_method,
    })
}

fn filter_name(dict: &lopdf::Dictionary, key: &[u8]) -> String {
    dict.get(key)
        .ok()
        .and_then(|n| n.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .unwrap_or_else(|| "Identity".to_string())
}

/// Derive the file key for R2-R4, trying the user password first and then
/// the owner password (Algorithm 7).
fn legacy_file_key_for_password(
    password: &[u8],
    p: &SecurityParams,
) -> crate::PdfResult<Vec<u8>> {
    let user_pad = pad_password(password);
    let key = legacy_file_key(&user_pad, p);
    if legacy_user_check(&key, p) {
        return Ok(key);
    }

    // Algorithm 7: recover the user password from /O using the owner password.
    let owner_pad = pad_password(password);
    let mut okey = md5_hash(&owner_pad).to_vec();
    if p.revision >= 3 {
        for _ in 0..50 {
            okey = md5_hash(&okey[..p.key_len]).to_vec();
        }
    }
    okey.truncate(p.key_len);
    let mut recovered = p.owner.get(..32).unwrap_or(&p.owner).to_vec();
    if p.revision == 2 {
        recovered = rc4_encrypt(&okey, &recovered);
    } else {
        for i in (0..=19u8).rev() {
            let k: Vec<u8> = okey.iter().map(|b| b ^ i).collect();
            recovered = rc4_encrypt(&k, &recovered);
        }
    }
    let key = legacy_file_key(&recovered, p);
    if legacy_user_check(&key, p) {
        return Ok(key);
    }
    Err(crate::PdfError::Encryption("Invalid password".into()))
}

/// Algorithm 2: file key from the padded user password.
fn legacy_file_key(padded_user: &[u8], p: &SecurityParams) -> Vec<u8> {
    let mut data = padded_user.to_vec();
    data.extend_from_slice(p.owner.get(..32).unwrap_or(&p.owner));
    data.extend_from_slice(&p.permissions.to_le_bytes());
    data.extend_from_slice(&p.file_id);
    if p.revision >= 4 && !p.encrypt_metadata {
        data.extend_from_slice(&[0xFF; 4]);
    }
    let mut hash = md5_hash(&data).to_vec();
    if p.revision >= 3 {
        for _ in 0..50 {
            hash = md5_hash(&hash[..p.key_len]).to_vec();
        }
    }
    hash.truncate(p.key_len);
    hash
}

/// Algorithm 4 (R2) / Algorithm 5 (R3+): verify a candidate file key
/// against the stored /U value.
fn legacy_user_check(key: &[u8], p: &SecurityParams) -> bool {
    let expected = compute_user_password_value(key, p.revision, &p.file_id);
    if p.revision == 2 {
        p.user.len() >= 32 && p.user[..32] == expected[..32]
    } else {
        p.user.len() >= 16 && p.user[..16] == expected[..16]
    }
}

/// Derive the R5/R6 file key from the user password (UE) or owner password (OE).
fn aesv3_file_key_for_password(
    password: &[u8],
    p: &SecurityParams,
) -> crate::PdfResult<Vec<u8>> {
    let password = &password[..password.len().min(127)];
    if p.user.len() < 48 {
        return Err(crate::PdfError::Parse("/U must be at least 48 bytes".into()));
    }
    let hash = |pw: &[u8], salt: &[u8], udata: &[u8]| -> Vec<u8> {
        if p.revision == 5 {
            let mut h = Sha256::new();
            h.update(pw);
            h.update(salt);
            h.update(udata);
            h.finalize().to_vec()
        } else {
            hash_2b(pw, salt, udata)
        }
    };

    // User password.
    if hash(password, &p.user[32..40], &[]) == p.user[..32] {
        let intermediate = hash(password, &p.user[40..48], &[]);
        if p.user_enc.len() < 32 {
            return Err(crate::PdfError::Parse("/UE must be 32 bytes".into()));
        }
        return aes256_nopad_decrypt(&intermediate, &p.user_enc[..32]);
    }

    // Owner password (hash input includes the 48-byte /U value).
    if p.owner.len() >= 48 && p.owner_enc.len() >= 32 {
        let udata = &p.user[..48];
        if hash(password, &p.owner[32..40], udata) == p.owner[..32] {
            let intermediate = hash(password, &p.owner[40..48], udata);
            return aes256_nopad_decrypt(&intermediate, &p.owner_enc[..32]);
        }
    }

    Err(crate::PdfError::Encryption("Invalid password".into()))
}

/// ISO 32000-2 Algorithm 2.B (R6 password hash).
fn hash_2b(password: &[u8], salt: &[u8], udata: &[u8]) -> Vec<u8> {
    let mut k = {
        let mut h = Sha256::new();
        h.update(password);
        h.update(salt);
        h.update(udata);
        h.finalize().to_vec()
    };
    let mut round = 0usize;
    loop {
        let mut k1 = Vec::with_capacity((password.len() + k.len() + udata.len()) * 64);
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let e = aes128_cbc_encrypt_nopad(&k[..16], &k[16..32], &k1);
        // The first 16 bytes of E interpreted as a big-endian integer, mod 3.
        // Since 256 == 1 (mod 3) this equals the byte sum mod 3.
        let sum: u32 = e[..16].iter().map(|&b| b as u32).sum();
        k = match sum % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        let last = *e.last().unwrap_or(&0) as usize;
        if round >= 64 && last <= round - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

/// Decrypt the object graph in place, skipping the /Encrypt dictionary and
/// cross-reference streams (which are never encrypted).
fn decrypt_objects(
    inner: &mut lopdf::Document,
    encrypt_ref: lopdf::ObjectId,
    file_key: &[u8],
    p: &SecurityParams,
) -> crate::PdfResult<()> {
    for (&id, obj) in inner.objects.iter_mut() {
        if id == encrypt_ref || is_exempt(obj, p.encrypt_metadata) {
            continue;
        }
        process_object(obj, id, file_key, p, true)?;
    }
    Ok(())
}

fn is_exempt(obj: &lopdf::Object, encrypt_metadata: bool) -> bool {
    if let lopdf::Object::Stream(stream) = obj {
        match stream.dict.get(b"Type").ok().and_then(|t| t.as_name().ok()) {
            Some(b"XRef") => return true,
            Some(b"Metadata") if !encrypt_metadata => return true,
            _ => {}
        }
    }
    false
}

fn process_object(
    obj: &mut lopdf::Object,
    id: lopdf::ObjectId,
    file_key: &[u8],
    p: &SecurityParams,
    decrypt: bool,
) -> crate::PdfResult<()> {
    match obj {
        lopdf::Object::String(data, format) => {
            *data = transform(p.str_method, file_key, id, data, decrypt)?;
            if decrypt {
                *format = lopdf::StringFormat::Literal;
            }
        }
        lopdf::Object::Stream(stream) => {
            for (_k, v) in stream.dict.iter_mut() {
                process_object(v, id, file_key, p, decrypt)?;
            }
            stream.content = transform(p.stm_method, file_key, id, &stream.content, decrypt)?;
        }
        lopdf::Object::Array(arr) => {
            for item in arr.iter_mut() {
                process_object(item, id, file_key, p, decrypt)?;
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (_k, v) in dict.iter_mut() {
                process_object(v, id, file_key, p, decrypt)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Apply a crypt method to one string or stream body.
fn transform(
    method: CryptMethod,
    file_key: &[u8],
    id: lopdf::ObjectId,
    data: &[u8],
    decrypt: bool,
) -> crate::PdfResult<Vec<u8>> {
    match method {
        CryptMethod::Identity => Ok(data.to_vec()),
        CryptMethod::Rc4 => Ok(rc4_encrypt(&object_key(file_key, id, false), data)),
        CryptMethod::AesV2 => {
            if !decrypt {
                return Err(crate::PdfError::Unsupported(
                    "Writing AES-encrypted PDFs is not supported".into(),
                ));
            }
            let key = object_key(file_key, id, true);
            aes_cbc_decrypt_iv(&key, data)
        }
        CryptMethod::AesV3 => {
            if !decrypt {
                return Err(crate::PdfError::Unsupported(
                    "Writing AES-256 encrypted PDFs is not supported".into(),
                ));
            }
            aes_cbc_decrypt_iv(file_key, data)
        }
    }
}

/// Algorithm 1: per-object key for RC4 and AESV2.
fn object_key(file_key: &[u8], id: lopdf::ObjectId, aes: bool) -> Vec<u8> {
    let mut input = file_key.to_vec();
    input.extend_from_slice(&id.0.to_le_bytes()[..3]);
    input.extend_from_slice(&id.1.to_le_bytes()[..2]);
    if aes {
        input.extend_from_slice(b"sAlT");
    }
    let hash = md5_hash(&input);
    let n = (file_key.len() + 5).min(16);
    hash[..n].to_vec()
}

/// Strip the 16-byte IV prefix, decrypt AES-CBC and remove PKCS#7 padding.
/// Empty input decrypts to empty output.
fn aes_cbc_decrypt_iv(key: &[u8], data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 32 || !data.len().is_multiple_of(16) {
        return Err(crate::PdfError::Parse(format!(
            "AES data must be an IV plus a whole number of blocks, got {} bytes",
            data.len()
        )));
    }
    let (iv, body) = data.split_at(16);
    let plain = cbc_decrypt(key, iv, body)?;
    pkcs7_unpad(&plain)
}

fn cbc_decrypt(key: &[u8], iv: &[u8], body: &[u8]) -> crate::PdfResult<Vec<u8>> {
    let mut out = Vec::with_capacity(body.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(&iv[..16]);
    match key.len() {
        16 => {
            let cipher = Aes128::new_from_slice(key)
                .map_err(|e| crate::PdfError::Encryption(format!("AES-128 init failed: {}", e)))?;
            for chunk in body.chunks(16) {
                let mut block = *GenericArray::from_slice(chunk);
                cipher.decrypt_block(&mut block);
                for i in 0..16 {
                    out.push(block[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }
        32 => {
            let cipher = Aes256::new_from_slice(key)
                .map_err(|e| crate::PdfError::Encryption(format!("AES-256 init failed: {}", e)))?;
            for chunk in body.chunks(16) {
                let mut block = *GenericArray::from_slice(chunk);
                cipher.decrypt_block(&mut block);
                for i in 0..16 {
                    out.push(block[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }
        n => {
            return Err(crate::PdfError::Encryption(format!(
                "unsupported AES key length {}",
                n
            )))
        }
    }
    Ok(out)
}

/// AES-256 CBC decryption with a zero IV and no padding (used for UE / OE).
fn aes256_nopad_decrypt(key: &[u8], data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    if !data.len().is_multiple_of(16) {
        return Err(crate::PdfError::Parse("UE/OE length is not a block multiple".into()));
    }
    cbc_decrypt(key, &[0u8; 16], data)
}

/// AES-128 CBC encryption with an explicit IV and no padding (used by Algorithm 2.B).
fn aes128_cbc_encrypt_nopad(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new_from_slice(key).expect("16-byte key");
    let mut out = Vec::with_capacity(data.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(&iv[..16]);
    for chunk in data.chunks(16) {
        let mut block = GenericArray::from([0u8; 16]);
        for i in 0..16 {
            block[i] = chunk[i] ^ prev[i];
        }
        cipher.encrypt_block(&mut block);
        out.extend_from_slice(&block);
        prev.copy_from_slice(&block);
    }
    out
}

pub fn encrypt_document(
    doc: &mut crate::PdfDocument,
    password: &str,
    permissions: u32,
) -> crate::PdfResult<()> {
    let revision = 2u16;
    let key_length = 40u16;
    let encryption = Encryption::new(revision, key_length, password, permissions);
    let params = SecurityParams {
        revision,
        key_len: 5,
        owner: encryption.owner_password.clone(),
        user: Vec::new(),
        owner_enc: Vec::new(),
        user_enc: Vec::new(),
        permissions,
        file_id: encryption.document_id.clone(),
        encrypt_metadata: encryption.encrypt_metadata,
        str_method: CryptMethod::Rc4,
        stm_method: CryptMethod::Rc4,
    };
    let key = legacy_file_key(&encryption.user_password, &params);
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
    for (&id, obj) in inner.objects.iter_mut() {
        process_object(obj, id, &key, &params, false)?;
    }
    write_encrypt_metadata(doc, &encryption, &key)
}

fn write_encrypt_metadata(
    doc: &mut crate::PdfDocument,
    encryption: &Encryption,
    file_key: &[u8],
) -> crate::PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;

    let u_value = compute_user_password_value(file_key, encryption.revision, &encryption.document_id);
    let mut encrypt_dict = lopdf::Dictionary::new();
    encrypt_dict.set("Filter", lopdf::Object::Name(b"Standard".to_vec()));
    encrypt_dict.set("V", lopdf::Object::Integer(1));
    encrypt_dict.set("R", lopdf::Object::Integer(encryption.revision as i64));
    encrypt_dict.set(
        "Length",
        lopdf::Object::Integer(encryption.key_length as i64),
    );
    encrypt_dict.set("P", lopdf::Object::Integer(encryption.permissions as i64));
    encrypt_dict.set(
        "O",
        lopdf::Object::String(
            encryption.owner_password.clone(),
            lopdf::StringFormat::Literal,
        ),
    );
    encrypt_dict.set(
        "U",
        lopdf::Object::String(u_value, lopdf::StringFormat::Literal),
    );
    encrypt_dict.set(
        "EncryptMetadata",
        lopdf::Object::Boolean(encryption.encrypt_metadata),
    );

    let encrypt_id = inner.add_object(lopdf::Object::Dictionary(encrypt_dict));
    inner
        .trailer
        .set("Encrypt", lopdf::Object::Reference(encrypt_id));

    let mut id_array = lopdf::Object::Array(Vec::new());
    if let lopdf::Object::Array(arr) = &mut id_array {
        arr.push(lopdf::Object::String(
            encryption.document_id.clone(),
            lopdf::StringFormat::Literal,
        ));
        arr.push(lopdf::Object::String(
            encryption.document_id.clone(),
            lopdf::StringFormat::Literal,
        ));
    }
    inner.trailer.set("ID", id_array);

    Ok(())
}

/// Pad or truncate a password to 32 bytes (Algorithm 2, step a).
fn pad_password(password: &[u8]) -> Vec<u8> {
    const PAD: [u8; 32] = [
        0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01,
        0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53,
        0x69, 0x7A,
    ];
    let mut padded = password[..password.len().min(32)].to_vec();
    padded.extend_from_slice(&PAD[..32 - padded.len()]);
    padded
}

/// Algorithm 3: the /O value for a given owner password (R2 only, as written).
fn compute_owner_password(user_password: &[u8]) -> Vec<u8> {
    let key = md5_hash(user_password);
    let mut encrypted = rc4_encrypt(&key[..5], user_password);
    encrypted.resize(32, 0);
    encrypted
}

/// Algorithm 4 (R2) / Algorithm 5 (R3+): the /U value for a file key.
/// `document_id` is the first element of the trailer /ID array.
pub fn compute_user_password_value(file_key: &[u8], revision: u16, document_id: &[u8]) -> Vec<u8> {
    let padding = pad_password(b"");
    if revision == 2 {
        let mut value = rc4_encrypt(file_key, &padding);
        value.resize(32, 0);
        return value;
    }
    let mut seed = padding;
    seed.extend_from_slice(document_id);
    let mut value = rc4_encrypt(file_key, &md5_hash(&seed));
    for i in 1..=19u8 {
        let k: Vec<u8> = file_key.iter().map(|b| b ^ i).collect();
        value = rc4_encrypt(&k, &value);
    }
    value.resize(32, 0);
    value
}

fn md5_hash(data: &[u8]) -> [u8; 16] {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(data);
    let mut result = [0u8; 16];
    result.copy_from_slice(&hasher.finalize());
    result
}

#[allow(clippy::needless_range_loop)]
pub fn rc4_encrypt(key: &[u8], data: &[u8]) -> Vec<u8> {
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

fn pkcs7_pad(data: &[u8], block_size: usize) -> Vec<u8> {
    let pad_len = block_size - (data.len() % block_size);
    let mut padded = data.to_vec();
    padded.extend(std::iter::repeat_n(pad_len as u8, pad_len));
    padded
}

fn pkcs7_unpad(data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    if data.is_empty() {
        return Err(crate::PdfError::Parse("Empty AES data".into()));
    }
    let pad_len = *data.last().unwrap() as usize;
    if pad_len == 0 || pad_len > 16 || data.len() < pad_len {
        return Err(crate::PdfError::Parse("Invalid AES padding".into()));
    }
    if data[data.len() - pad_len..]
        .iter()
        .any(|&b| b != pad_len as u8)
    {
        return Err(crate::PdfError::Parse("Invalid AES padding".into()));
    }
    Ok(data[..data.len() - pad_len].to_vec())
}

/// AES-128 CBC encryption with a zero IV and PKCS#7 padding. This is the
/// primitive exposed for callers; PDF AESV2 streams use an IV prefix instead.
pub fn aes128_cbc_encrypt(key: &[u8], data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    if key.len() != 16 {
        return Err(crate::PdfError::Encryption(
            "AES-128 key must be 16 bytes".into(),
        ));
    }
    let cipher = Aes128::new_from_slice(key)
        .map_err(|e| crate::PdfError::Encryption(format!("AES-128 init failed: {}", e)))?;
    let block_size = 16usize;
    let padded = pkcs7_pad(data, block_size);
    let mut result = Vec::with_capacity(padded.len());
    let mut prev = [0u8; 16];
    for chunk in padded.chunks(block_size) {
        let mut block = GenericArray::from([0u8; 16]);
        block.copy_from_slice(chunk);
        for i in 0..16 {
            block[i] ^= prev[i];
        }
        cipher.encrypt_block(&mut block);
        result.extend_from_slice(&block);
        prev.copy_from_slice(&block);
    }
    Ok(result)
}

/// Inverse of [`aes128_cbc_encrypt`] (zero IV, PKCS#7 padding).
pub fn aes128_cbc_decrypt(key: &[u8], data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    if key.len() != 16 {
        return Err(crate::PdfError::Encryption(
            "AES-128 key must be 16 bytes".into(),
        ));
    }
    if !data.len().is_multiple_of(16) {
        return Err(crate::PdfError::Parse(
            "AES data length not multiple of 16".into(),
        ));
    }
    let plain = cbc_decrypt(key, &[0u8; 16], data)?;
    pkcs7_unpad(&plain)
}
