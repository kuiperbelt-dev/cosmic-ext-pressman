//! Whether two sightings of a printer are one device.
//!
//! The rules (a different UUID or serial number keeps two apart; a shared one, a shared DNS-SD
//! name or a shared address joins them, the last only for models that fit) are taken over from
//! `printers-core/src/grouping/evidence.rs` of cosmic-printers (github.com/Abd002/cosmic-printers),
//! GPL-3.0, by Abdelrahman Khalifa, commit 9524b0a.

use std::collections::BTreeSet;

use crate::address::{Parts, decode, split};

/// What one or several sightings tell about a device.
#[derive(Debug, Clone, Default)]
pub(crate) struct Identity {
    uuids: BTreeSet<String>,
    serials: BTreeSet<String>,
    /// DNS-SD instance names, letters and digits only: CUPS writes them into queue addresses
    /// with other characters than they are announced with.
    services: BTreeSet<String>,
    addresses: BTreeSet<String>,
    /// Host and port, or host, port and queue for a print server's shared queue.
    endpoints: BTreeSet<String>,
    models: BTreeSet<String>,
    usb: bool,
    /// A USB printer that this machine offers over IPP (ipp-usb names it so).
    usb_bridge: bool,
}

fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Identity {
    pub fn uuid(&mut self, uuid: &str) {
        let uuid = uuid.trim().to_ascii_lowercase();
        let uuid = uuid.strip_prefix("urn:uuid:").unwrap_or(&uuid);
        if !uuid.is_empty() {
            self.uuids.insert(uuid.into());
        }
    }

    pub fn serial(&mut self, serial: &str) {
        let serial = serial.trim().to_ascii_uppercase();
        if !serial.is_empty() {
            self.serials.insert(serial);
        }
    }

    pub fn model(&mut self, model: &str) {
        let model = letters(model);
        if !model.is_empty() && model != "unknown" {
            self.models.insert(model);
        }
    }

    pub fn service(&mut self, name: &str) {
        if name.trim_end().ends_with("(USB)") {
            self.usb_bridge = true;
        }
        let name = letters(name);
        if !name.is_empty() {
            self.services.insert(name);
        }
    }

    /// The host and port a printer answers at, and the path there.
    pub fn endpoint(&mut self, host: &str, port: u16, path: &str) {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let queue = ["/printers/", "/classes/"]
            .iter()
            .any(|p| path.starts_with(p));
        let queue = if queue { path } else { "" };
        self.endpoints.insert(format!("{host} {port}{queue}"));
    }

    /// Takes in what a device address says.
    pub fn address(&mut self, uri: &str) {
        let Some(Parts {
            scheme,
            host,
            port,
            path,
            query,
        }) = split(uri)
        else {
            return;
        };
        self.addresses
            .insert(uri.trim_end_matches('/').to_ascii_lowercase());
        for (name, value) in query.split('&').filter_map(|p| p.split_once('=')) {
            match name {
                "uuid" => self.uuid(value),
                "serial" => self.serial(&decode(value)),
                _ => {}
            }
        }
        if scheme == "usb" {
            self.usb = true;
            self.model(&decode(path.trim_start_matches('/')));
            return;
        }
        if scheme == "implicitclass" {
            self.service(&decode(&host));
            return;
        }
        let host = decode(&host);
        let trimmed = host.trim_end_matches('.');
        let name = [
            "._ipps._tcp.",
            "._ipp._tcp.",
            "._printer._tcp.",
            "._pdl-datastream._tcp.",
        ]
        .iter()
        .find_map(|kind| trimmed.rsplit_once(kind));
        match name {
            Some((name, _)) => self.service(name),
            None => {
                let usual = match scheme.as_str() {
                    "socket" => 9100,
                    "lpd" => 515,
                    "http" => 80,
                    "https" => 443,
                    _ => 631,
                };
                // A printer's raw and IPP ports are one device.
                let port = port.unwrap_or(usual);
                let port = if matches!(port, 9100 | 515) {
                    631
                } else {
                    port
                };
                self.endpoint(&host, port, path);
            }
        }
    }

    fn models_fit(&self, other: &Identity) -> bool {
        self.models.is_empty()
            || other.models.is_empty()
            || self.models.iter().any(|a| {
                other
                    .models
                    .iter()
                    .any(|b| a.contains(b.as_str()) || b.contains(a.as_str()))
            })
    }

    pub fn same(&self, other: &Identity) -> bool {
        let shared = |a: &BTreeSet<String>, b: &BTreeSet<String>| !a.is_disjoint(b);
        let differ = |a: &BTreeSet<String>, b: &BTreeSet<String>| {
            !a.is_empty() && !b.is_empty() && !shared(a, b)
        };
        if differ(&self.uuids, &other.uuids) || differ(&self.serials, &other.serials) {
            return false;
        }
        if shared(&self.uuids, &other.uuids)
            || shared(&self.serials, &other.serials)
            || shared(&self.services, &other.services)
            || shared(&self.addresses, &other.addresses)
        {
            return true;
        }
        let bridged = (self.usb && other.usb_bridge) || (other.usb && self.usb_bridge);
        let modeled = !self.models.is_empty() && !other.models.is_empty();
        (shared(&self.endpoints, &other.endpoints) && self.models_fit(other))
            || (bridged && modeled && self.models_fit(other))
    }

    pub fn absorb(&mut self, other: Identity) {
        self.uuids.extend(other.uuids);
        self.serials.extend(other.serials);
        self.services.extend(other.services);
        self.addresses.extend(other.addresses);
        self.endpoints.extend(other.endpoints);
        self.models.extend(other.models);
        self.usb |= other.usb;
        self.usb_bridge |= other.usb_bridge;
    }
}

/// Which of `seen` are one device: the positions, grouped, in the order first seen.
pub(crate) fn group(seen: &[Identity]) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Identity, Vec<usize>)> = Vec::new();
    for (i, one) in seen.iter().enumerate() {
        let mut joined = (one.clone(), vec![i]);
        // What one sighting adds can join groups that had nothing in common.
        while let Some(at) = groups.iter().position(|(known, _)| known.same(&joined.0)) {
            let (known, members) = groups.remove(at);
            joined.0.absorb(known);
            joined.1.extend(members);
        }
        joined.1.sort_unstable();
        groups.push(joined);
    }
    let mut groups: Vec<Vec<usize>> = groups.into_iter().map(|g| g.1).collect();
    groups.sort_by_key(|g| g[0]);
    groups
}
