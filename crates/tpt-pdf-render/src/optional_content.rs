//! Optional content (layer) visibility for rendering.
//!
//! A marked-content sequence tagged `/OC` with a property name is hidden when
//! the optional content group (OCG) or membership dictionary (OCMD) it names
//! is off in the default configuration (`/OCProperties /D`). The lookup is done
//! here against the raw `lopdf` document because `tpt_pdf_core::ocg` reports
//! layers by index and does not expose object ids.
//!
//! Not handled: `/VE` visibility expressions (treated as absent), per-usage
//! `/Usage` state, alternate configurations in `/Configs`, and `/OC` entries on
//! XObjects or annotations.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId};

/// Recursion guard for nested membership dictionaries.
const MAX_OCMD_DEPTH: u32 = 8;

/// The default optional-content configuration of a document.
#[derive(Debug, Default)]
pub(crate) struct OptionalContent {
    /// OCGs listed in `/D /OFF`.
    off: HashSet<ObjectId>,
    /// OCGs listed in `/D /ON`; only meaningful when `base_off` is set.
    on: HashSet<ObjectId>,
    /// `/D /BaseState /OFF`: every OCG is off unless listed in `/ON`.
    base_off: bool,
}

impl OptionalContent {
    /// Reads `/Root /OCProperties /D`. Documents without optional content give
    /// an empty configuration, which hides nothing.
    pub(crate) fn load(doc: &Document) -> Self {
        let mut config = OptionalContent::default();
        let Some(catalog) = doc
            .trailer
            .get(b"Root")
            .ok()
            .and_then(|root| resolve_dict(doc, root))
        else {
            return config;
        };
        let Some(props) = catalog
            .get(b"OCProperties")
            .ok()
            .and_then(|o| resolve_dict(doc, o))
        else {
            return config;
        };
        let Some(default) = props.get(b"D").ok().and_then(|o| resolve_dict(doc, o)) else {
            return config;
        };
        config.off = ref_set(doc, default.get(b"OFF").ok());
        config.on = ref_set(doc, default.get(b"ON").ok());
        config.base_off = default
            .get(b"BaseState")
            .ok()
            .and_then(|o| o.as_name().ok())
            == Some(b"OFF".as_slice());
        config
    }

    /// Whether content tagged with the OCG or OCMD `id` should be painted.
    pub(crate) fn is_visible(&self, doc: &Document, id: ObjectId) -> bool {
        self.visible_at(doc, id, 0)
    }

    fn visible_at(&self, doc: &Document, id: ObjectId, depth: u32) -> bool {
        if depth > MAX_OCMD_DEPTH {
            return true;
        }
        let dict = match doc.get_object(id) {
            Ok(Object::Dictionary(d)) => d,
            _ => return true,
        };
        if dict.get(b"Type").ok().and_then(|o| o.as_name().ok()) == Some(b"OCMD".as_slice()) {
            return self.membership_visible(doc, dict, depth);
        }
        // An OCG (or anything else): hidden if listed in /OFF, or if the
        // default state is OFF and it is not listed in /ON.
        let hidden = self.off.contains(&id) || (self.base_off && !self.on.contains(&id));
        !hidden
    }

    /// Evaluates an OCMD's `/OCGs` under its `/P` visibility policy.
    fn membership_visible(&self, doc: &Document, ocmd: &Dictionary, depth: u32) -> bool {
        let members = match ocmd.get(b"OCGs").ok() {
            Some(Object::Reference(r)) => vec![*r],
            Some(Object::Array(items)) => {
                items.iter().filter_map(|o| o.as_reference().ok()).collect()
            }
            _ => Vec::new(),
        };
        if members.is_empty() {
            return true;
        }
        let states: Vec<bool> = members
            .iter()
            .map(|m| self.visible_at(doc, *m, depth + 1))
            .collect();
        let policy = ocmd.get(b"P").ok().and_then(|o| o.as_name().ok());
        match policy {
            Some(b"AllOn") => states.iter().all(|v| *v),
            Some(b"AnyOff") => states.iter().any(|v| !*v),
            Some(b"AllOff") => states.iter().all(|v| !*v),
            // AnyOn is the default policy.
            _ => states.iter().any(|v| *v),
        }
    }
}

/// Finds the object id that the page resources' `/Properties` dictionary maps
/// `name` to. Returns `None` for direct (inline) entries, which have no id.
pub(crate) fn properties_ref(
    doc: &Document,
    resources: Option<&Dictionary>,
    name: &str,
) -> Option<ObjectId> {
    let props = resolve_dict(doc, resources?.get(b"Properties").ok()?)?;
    props.get(name.as_bytes()).ok()?.as_reference().ok()
}

fn resolve_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match obj {
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

fn ref_set(doc: &Document, obj: Option<&Object>) -> HashSet<ObjectId> {
    let Some(obj) = obj else {
        return HashSet::new();
    };
    let array = match obj {
        Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_array().ok()),
        Object::Array(items) => Some(items),
        _ => None,
    };
    array
        .map(|items| items.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default()
}
