//! EDS sources: the registry's key files, which of them are address books, and the account each belongs to.

use std::collections::HashMap;

/// Backends that are not a local copy of the user's data: a directory search hits the network per call.
const SKIPPED_BACKENDS: &[&str] = &["ldap"];

/// One source as the registry lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSource {
    pub uid: String,
    /// The source's key file.
    pub data: String,
    /// "connected", "awaiting-credentials", ... or empty.
    pub status: String,
}

/// An address book source with what the sidebar needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSource {
    pub uid: String,
    pub name: String,
    pub account: String,
    /// The UID of the source at the top of the book's parents that is no built-in template: the account's,
    /// or the book's own.
    pub account_uid: String,
    pub status: String,
    /// True when the book or one of its parents waits for a new sign-in.
    pub needs_sign_in: bool,
    /// The backend that serves the book: "local", "carddav", "google" and so on.
    pub backend: String,
}

/// A value from a key file section.
pub fn key_value<'a>(data: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in data.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name == section;
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim());
        }
    }
    None
}

fn has_section(data: &str, section: &str) -> bool {
    data.lines()
        .any(|l| l.trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')) == Some(section))
}

fn is_enabled(data: &str) -> bool {
    key_value(data, "Data Source", "Enabled").is_none_or(|v| !v.eq_ignore_ascii_case("false"))
}

/// True for an enabled address book that is a local copy of the user's contacts.
pub fn is_address_book(data: &str) -> bool {
    if !has_section(data, "Address Book") || !is_enabled(data) {
        return false;
    }
    let backend = key_value(data, "Address Book", "BackendName").unwrap_or("");
    !SKIPPED_BACKENDS.contains(&backend)
}

/// The enabled address books among `sources`, sorted by UID.
pub fn address_books(sources: &[RawSource]) -> Vec<BookSource> {
    let by_uid: HashMap<&str, &RawSource> = sources.iter().map(|s| (s.uid.as_str(), s)).collect();
    let parent_of = |s: &RawSource| {
        key_value(&s.data, "Data Source", "Parent")
            .and_then(|p| by_uid.get(p).copied())
            .filter(|p| p.uid != s.uid)
    };
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| is_address_book(&s.data)) {
        let mut needs_sign_in = s.status == "awaiting-credentials";
        // The account is the highest parent that is not one of EDS's built-in templates
        // ("local-stub", "google-stub").
        let mut account_source: Option<&RawSource> = None;
        let mut top = s;
        for _ in 0..8 {
            let Some(parent) = parent_of(top) else { break };
            needs_sign_in |= parent.status == "awaiting-credentials";
            if !parent.uid.ends_with("-stub") {
                account_source = Some(parent);
            }
            top = parent;
        }
        let account = account_source
            .and_then(|a| key_value(&a.data, "Data Source", "DisplayName"))
            .unwrap_or("")
            .to_string();
        out.push(BookSource {
            uid: s.uid.clone(),
            name: key_value(&s.data, "Data Source", "DisplayName")
                .filter(|n| !n.is_empty())
                .unwrap_or(&s.uid)
                .to_string(),
            account,
            account_uid: account_source.map_or(&s.uid, |a| &a.uid).clone(),
            status: s.status.clone(),
            needs_sign_in,
            backend: key_value(&s.data, "Address Book", "BackendName")
                .unwrap_or("")
                .to_string(),
        });
    }
    out.sort_by(|a, b| a.uid.cmp(&b.uid));
    out
}
