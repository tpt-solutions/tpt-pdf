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
}

pub fn decrypt_document(_doc: &mut crate::PdfDocument, _password: &str) -> crate::PdfResult<()> {
    todo!("Implement RC4/AES decryption")
}

pub fn encrypt_document(
    _doc: &mut crate::PdfDocument,
    _password: &str,
    _permissions: u32,
) -> crate::PdfResult<()> {
    todo!("Implement RC4/AES encryption")
}
