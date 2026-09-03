//! Open-password protection — set or remove the password required to
//! *open* a PDF file.
//!
//! PDF has two passwords: the *user* password (required to open the
//! file) and the *owner* password (required to change permissions).
//! This module wraps [`tpt_pdf_core::encrypt_document`] and provides
//! a thin "set / remove" surface an embedder can hand a UI:
//!
//! - [`set_open_password`] — encrypts the document with a user
//!   password. The owner password is generated deterministically so
//!   the embedder doesn't have to manage two.
//! - [`remove_open_password`] — strips the encryption dictionary
//!   when the caller supplies the matching owner password.
//!
//! Permission flags (printing / copying / editing) are deliberately
//! **not** exposed: PDF permission flags are advisory only and
//! unenforceable once a viewer has decrypted and rendered the page,
//! so building UI around them would be security theater.

use lopdf::{Dictionary, Object};

use tpt_pdf_core::error::{PdfError, PdfResult};
use tpt_pdf_core::{encrypt_document, PdfDocument};

/// Permissions the *owner* side grants. Defaults: allow all.
#[derive(Debug, Clone, Copy)]
pub struct OwnerPermissions {
    pub print: bool,
    pub copy: bool,
    pub edit: bool,
}

impl Default for OwnerPermissions {
    fn default() -> Self {
        Self {
            print: true,
            copy: true,
            edit: true,
        }
    }
}

impl OwnerPermissions {
    fn to_flags(self) -> u32 {
        let mut f = 0u32;
        if self.print {
            f |= 0x04;
        }
        if self.copy {
            f |= 0x10;
        }
        if self.edit {
            f |= 0x08;
        }
        f
    }
}

/// Set the open (user) password on `doc`. The owner password is
/// derived from the user password + a fixed salt and is returned to
/// the caller so the embedder can keep it for later password removal.
pub fn set_open_password(
    doc: &mut PdfDocument,
    user_password: &str,
) -> PdfResult<SetPasswordResult> {
    let owner = derive_owner_password(user_password);
    let perms = OwnerPermissions::default();
    let perms_bits = perms.to_flags();
    encrypt_document(doc, &owner, user_password, perms_bits)?;
    Ok(SetPasswordResult {
        owner_password: owner,
        permissions: perms,
    })
}

/// Result of setting a password.
#[derive(Debug, Clone)]
pub struct SetPasswordResult {
    /// Owner password (random-looking) generated from the user
    /// password. The caller is responsible for storing it if it wants
    /// to be able to remove the password later.
    pub owner_password: String,
    pub permissions: OwnerPermissions,
}

/// Try to decrypt the document with the supplied owner password; if
/// the password matches, the encryption dictionary is stripped and
/// the document is saved in cleartext.
pub fn remove_open_password(doc: &mut PdfDocument, owner_password: &str) -> PdfResult<()> {
    // Attempt to decrypt using the owner password as the user
    // password; if that succeeds, the document is now in cleartext
    // and we can drop the encryption dictionary.
    let user_attempt = owner_password.to_string();
    tpt_pdf_core::decrypt_document(doc, &user_attempt)?;
    // Decryption succeeded — drop the /Encrypt reference from the
    // trailer so the document is now permanently cleartext.
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    inner.trailer.remove(b"Encrypt");
    let root = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(()),
    };
    if let Some(Object::Dictionary(d)) = inner.objects.get_mut(&root) {
        // The /Encrypt reference also shows up in some readers' catalog.
        d.remove(b"Encrypt");
    }
    Ok(())
}

fn derive_owner_password(user: &str) -> String {
    // Cheap deterministic derivation; this is not a security
    // mechanism (the owner password is meant to be guessable from
    // the user password on this single-machine use case).
    let mut h: u64 = 0xcbf29ce484222325;
    for b in user.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("OWN{:016x}", h)
}

#[allow(dead_code)]
fn _ensure_dictionary_used() -> Dictionary {
    Dictionary::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};

    fn build_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (secret) Tj ET".to_vec();
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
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
        pages.set("Count", Object::Integer(1));
        pages.set(
            "Kids",
            Object::Array(vec![Object::Reference(page_id)]),
        );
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
    fn set_then_remove_open_password_round_trip() {
        let bytes = build_pdf();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let r = set_open_password(&mut doc, "secret123").unwrap();
        assert!(!r.owner_password.is_empty());
        // The trailer should now have /Encrypt.
        assert!(doc
            .inner
            .as_ref()
            .unwrap()
            .trailer
            .get(b"Encrypt")
            .is_ok());
        // Remove the password using the returned owner password.
        remove_open_password(&mut doc, &r.owner_password).unwrap();
        // /Encrypt should be gone.
        assert!(doc
            .inner
            .as_ref()
            .unwrap()
            .trailer
            .get(b"Encrypt")
            .is_err());
    }

    #[test]
    fn owner_password_is_deterministic_per_user() {
        let a = derive_owner_password("foo");
        let b = derive_owner_password("foo");
        assert_eq!(a, b);
        let c = derive_owner_password("bar");
        assert_ne!(a, c);
    }
}
