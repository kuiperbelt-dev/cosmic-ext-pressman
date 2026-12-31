//! The printer at an address somebody typed. Nothing but its description is asked for, without
//! a name or password, and only of the host typed. Avahi is asked about the name it gives.

use std::time::{Duration, Instant};

use crate::address::{Target, split};
use crate::client::Client;
use crate::discover::{announced_address, queue_identity};
use crate::found::{Connection, Found, Sighting, clean, list, web};
use crate::identity::Identity;
use crate::printer::{About, Failure, Question, Told, ask, listens};
use crate::watch::Bus;

/// How long the whole search at one address may take.
const LIMIT: Duration = Duration::from_secs(10);
/// How long one question may take.
const ONE: Duration = Duration::from_secs(3);
/// Where a printer answers when the address names no path.
const PATHS: &[&str] = &["/ipp/print", "/ipp/printer", "/ipp", "/"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupError {
    NotAnAddress,
    NoAnswer,
    /// Something answers there that is not a printer speaking IPP.
    NotAPrinter,
    SignIn,
}

/// What a typed address means: the host and port, whether to use TLS (`None`: either), and the
/// path if one was given.
fn read(text: &str) -> Option<(String, u16, Option<bool>, Option<String>)> {
    let text = text.trim();
    if text.is_empty() || text.len() > 1024 || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let whole = if text.contains("://") {
        text.to_owned()
    } else if text.matches(':').count() > 1 && !text.starts_with('[') {
        format!("ipp://[{text}]")
    } else {
        format!("ipp://{text}")
    };
    if whole.contains('@') {
        return None;
    }
    let parts = split(&whole)?;
    let (tls, usual) = match parts.scheme.as_str() {
        "ipp" => (false, 631),
        "ipps" => (true, 631),
        "http" => (false, 80),
        "https" => (true, 443),
        _ => return None,
    };
    let fits = |b: u8| b.is_ascii_alphanumeric() || b".-_:%".contains(&b);
    if parts.host.is_empty() || !parts.host.bytes().all(fits) {
        return None;
    }
    let path = (!matches!(parts.path, "" | "/")).then(|| parts.path.to_owned());
    let tls = (text.contains("://") || parts.port == Some(443)).then_some(tls);
    Some((parts.host, parts.port.unwrap_or(usual), tls, path))
}

/// Asks the printer at `target` to describe itself.
pub(crate) fn describe(target: &mut Target, limit: Duration) -> Result<About, Failure> {
    match ask(target, "anonymous", Question::About, limit)? {
        Told::About(about) => Ok(*about),
        _ => Err(Failure::NoAnswer),
    }
}

fn found(target: &Target, about: About) -> Found {
    let text = |v: &Option<String>| v.as_deref().map(clean).filter(|v| !v.is_empty());
    let model = text(&about.model);
    let address = target.uri();
    Found {
        id: address.clone(),
        name: text(&about.dns_sd_name)
            .or_else(|| text(&about.info))
            .or_else(|| model.clone())
            .unwrap_or_else(|| clean(&target.host)),
        model,
        connection: if target.is_a_queue() {
            Connection::Shared {
                host: target.host.clone(),
            }
        } else {
            Connection::Network
        },
        address,
        location: text(&about.location),
        color: about.color,
        two_sided: about.two_sided,
        web_page: about.more_info.as_deref().and_then(web),
        ..Found::default()
    }
}

fn at(text: &str) -> Result<(Target, About), LookupError> {
    let (host, port, tls, path) = read(text).ok_or(LookupError::NotAnAddress)?;
    let until = Instant::now() + LIMIT;
    let target = |tls: bool, path: &str| Target {
        tls,
        host: host.clone(),
        port,
        resource: path.into(),
    };
    if !listens(&target(false, "/"), ONE) {
        return Err(LookupError::NoAnswer);
    }
    let paths: Vec<&str> = match &path {
        Some(path) => vec![path],
        None => PATHS.to_vec(),
    };
    for tls in tls.map_or(vec![false, true], |t| vec![t]) {
        for path in &paths {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LookupError::NotAPrinter);
            }
            let mut target = target(tls, path);
            match describe(&mut target, left.min(ONE)) {
                Ok(about) => return Ok((target, about)),
                Err(Failure::SignIn) => return Err(LookupError::SignIn),
                Err(_) => {}
            }
        }
    }
    Err(LookupError::NotAPrinter)
}

impl Client {
    /// The printer at `text`: an IP address, a host name, either with a port, or an `ipp`,
    /// `ipps`, `http` or `https` address. It takes 10 seconds at most, apart from looking up the
    /// name. A printer that also announces itself is given with its announced address.
    pub fn printer_at(&self, bus: &Bus, text: &str) -> Result<Found, LookupError> {
        let (target, about) = at(text)?;
        let mut identity = Identity::default();
        identity.address(&target.uri());
        if let Some(uuid) = &about.uuid {
            identity.uuid(uuid);
        }
        let announced = about.dns_sd_name.as_deref().and_then(|name| {
            let address = announced_address(bus, name, about.uuid.as_deref(), &target.host)?;
            identity.service(name);
            Some(address)
        });
        let mut found = found(&target, about);
        if let Some(address) = announced {
            found.id.clone_from(&address);
            found.address = address;
        }
        let sighting = Sighting {
            identity,
            found,
            name_rank: 0,
        };
        let queues: Vec<(String, Identity)> = self
            .saved_printers()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| Some((p.name, queue_identity(&p.address?, bus))))
            .collect();
        Ok(list(&[sighting], &queues).remove(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_could_reach_further_than_the_host_is_refused() {
        for wrong in [
            "ipp://me:secret@desk/",
            "desk\r\nHost:x",
            "file:///etc/passwd",
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }
}
