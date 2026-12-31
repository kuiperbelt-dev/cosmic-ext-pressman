//! A printer that could be added, put together from every way it was seen.

use crate::address::{Parts, decode, split};
use crate::identity::{Identity, group};
use crate::kind::{self, Hints, Kind, Machine};

/// How a printer is reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Connection {
    #[default]
    Network,
    Usb,
    /// Another computer offers it.
    Shared {
        host: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Tells the entry from the others, and stays the same while a search goes on.
    pub id: String,
    /// The name to show, and to give [`crate::Client::add`].
    pub name: String,
    pub model: Option<String>,
    pub connection: Connection,
    /// The device address to add it with.
    pub address: String,
    pub location: Option<String>,
    /// `None` where nothing said.
    pub color: Option<bool>,
    pub two_sided: Option<bool>,
    pub scans: Option<bool>,
    pub fax: Option<bool>,
    /// The queue it is already set up as.
    pub queue: Option<String>,
    /// It does not speak IPP, so it cannot be added without a driver.
    pub needs_driver: bool,
    /// An `http` or `https` address.
    pub web_page: Option<String>,
}

impl Found {
    /// The sort of machine and its parts, from what the search has told of it.
    pub fn sort(&self) -> (Kind, Machine) {
        let bit = |yes, bit| if yes == Some(true) { bit } else { 0 };
        let hints = Hints {
            printer_type: bit(self.color, kind::COLOR) | bit(self.scans, kind::SCANNER),
            model: self.model.as_deref().unwrap_or_default(),
            device_uri: &self.address,
            ..Hints::default()
        };
        let sort = kind::classify(&hints);
        let mut machine = kind::machine(&hints, sort);
        machine.announce(self.scans == Some(true), self.fax == Some(true));
        (sort, machine)
    }
}

/// One way a device was seen.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sighting {
    pub identity: Identity,
    pub found: Found,
    /// How good `found.name` is: an announced name beats a model.
    pub name_rank: u8,
}

/// Text from a device or a file, fit to show: without control and direction characters, and
/// short.
pub(crate) fn clean(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    let kept: String = text.chars().filter(|&c| !hidden(c)).take(128).collect();
    kept.trim().to_owned()
}

/// `url` when it is an `http` or `https` address that can be handed to a browser.
pub(crate) fn web(url: &str) -> Option<String> {
    let parts = split(url)?;
    let signed_in = url.split('/').nth(2).is_some_and(|a| a.contains('@'));
    (matches!(parts.scheme.as_str(), "http" | "https")
        && !parts.host.is_empty()
        && !signed_in
        && url.len() <= 1024
        && url.bytes().all(|b| b.is_ascii_graphic()))
    .then(|| url.to_owned())
}

/// Which of a device's addresses to add it with; lower is better. CUPS's own `dnssd` address
/// outlasts a change of the printer's IP address.
fn preference(address: &str) -> u8 {
    let Some(Parts { scheme, host, .. }) = split(address) else {
        return 9;
    };
    match scheme.as_str() {
        "dnssd" => 0,
        "ipps" if host.ends_with(".local") => 1,
        "ipp" if host.ends_with(".local") => 2,
        "ipps" => 3,
        "ipp" => 4,
        "usb" => 5,
        "socket" => 6,
        _ => 7,
    }
}

/// Whether CUPS can set a queue up there without a driver.
pub(crate) fn speaks_ipp(address: &str) -> bool {
    split(address).is_some_and(|p| match p.scheme.as_str() {
        "ipp" | "ipps" => true,
        // Old network printing is announced too, under other service types.
        "dnssd" => ["._ipp._tcp", "._ipps._tcp"]
            .iter()
            .any(|kind| p.host.contains(kind)),
        _ => false,
    })
}

/// The host a `dnssd` or network address names, for a shared printer.
pub(crate) fn host_of(address: &str) -> String {
    split(address).map_or_else(String::new, |p| decode(&p.host))
}

/// One entry for each device, in the order first seen. `queues` are the printers set up: a name
/// and what its address says.
pub(crate) fn list(seen: &[Sighting], queues: &[(String, Identity)]) -> Vec<Found> {
    let identities: Vec<Identity> = seen.iter().map(|s| s.identity.clone()).collect();
    group(&identities)
        .into_iter()
        .map(|members| {
            let all: Vec<&Sighting> = members.iter().map(|&i| &seen[i]).collect();
            let mut identity = Identity::default();
            all.iter().for_each(|s| identity.absorb(s.identity.clone()));
            let best = all
                .iter()
                .min_by_key(|s| preference(&s.found.address))
                .expect("a group has a member");
            let named = all
                .iter()
                .min_by_key(|s| s.name_rank)
                .expect("a group has a member");
            let first = |get: fn(&Found) -> Option<String>| all.iter().find_map(|s| get(&s.found));
            let any = |get: fn(&Found) -> Option<bool>| {
                let said: Vec<bool> = all.iter().filter_map(|s| get(&s.found)).collect();
                (!said.is_empty()).then(|| said.contains(&true))
            };
            let connection = |wanted: fn(&Connection) -> bool| {
                all.iter()
                    .map(|s| &s.found.connection)
                    .find(|c| wanted(c))
                    .cloned()
            };
            Found {
                id: all[0].found.address.clone(),
                name: named.found.name.clone(),
                model: first(|f| f.model.clone()),
                connection: connection(|c| *c == Connection::Usb)
                    .or_else(|| {
                        connection(|c| matches!(c, Connection::Shared { host } if !host.is_empty()))
                    })
                    .or_else(|| connection(|c| matches!(c, Connection::Shared { .. })))
                    .unwrap_or_default(),
                address: best.found.address.clone(),
                location: first(|f| f.location.clone()),
                color: any(|f| f.color),
                two_sided: any(|f| f.two_sided),
                scans: any(|f| f.scans),
                fax: any(|f| f.fax),
                queue: queues
                    .iter()
                    .find(|(_, q)| q.same(&identity))
                    .map(|(name, _)| name.clone()),
                needs_driver: !speaks_ipp(&best.found.address),
                web_page: first(|f| f.web_page.clone()),
            }
        })
        .collect()
}
