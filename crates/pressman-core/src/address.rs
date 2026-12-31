//! Where a queue's printer is, from the queue's device address.

use cosmic_ext_devices::mdns::{self, ANY, IPV4, Service};

use crate::watch::Bus;

/// A printer that speaks IPP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// The path of its address, starting with `/`.
    pub resource: String,
}

impl Target {
    /// The host as it stands in an address.
    pub fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn uri(&self) -> String {
        let scheme = if self.tls { "ipps" } else { "ipp" };
        format!("{scheme}://{}{}", self.authority(), self.resource)
    }

    /// The address is another print server's queue, whose counts are filters' counts too.
    pub fn is_a_queue(&self) -> bool {
        ["/printers/", "/classes/"]
            .iter()
            .any(|p| self.resource.starts_with(p))
    }
}

/// What a queue's `device-uri` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Device {
    At(Target),
    /// A DNS-SD service still to be looked up.
    Service {
        name: String,
        kind: String,
        domain: String,
    },
    /// cups-browsed picks a destination for each job.
    PerJob,
}

/// The pieces of a device address, as written.
pub(crate) struct Parts<'a> {
    pub scheme: String,
    /// Without sign-in and brackets, still percent-encoded.
    pub host: String,
    pub port: Option<u16>,
    pub path: &'a str,
    pub query: &'a str,
}

/// `None` for text that is not `scheme://…`.
pub(crate) fn split(uri: &str) -> Option<Parts<'_>> {
    let (scheme, rest) = uri.split_once("://")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let (host, port) = match authority.strip_prefix('[') {
        Some(six) => {
            let (host, after) = six.split_once(']')?;
            (host, after.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let port = match port {
        Some(p) => Some(p.parse().ok()?),
        None => None,
    };
    Some(Parts {
        scheme: scheme.to_ascii_lowercase(),
        host: host.into(),
        port,
        path,
        query,
    })
}

pub(crate) fn decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let decoded = (b == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match decoded {
            Some(d) => {
                bytes.push(d);
                rest = &tail[2..];
            }
            None => {
                bytes.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `name._ipps._tcp.local` as name, kind and domain, for the two kinds that speak IPP.
fn service(host: &str) -> Option<Device> {
    let host = host.strip_suffix('.').unwrap_or(host);
    ["_ipps._tcp", "_ipp._tcp"].iter().find_map(|kind| {
        let (name, domain) = host.rsplit_once(&format!(".{kind}."))?;
        (!name.is_empty() && !domain.is_empty()).then(|| Device::Service {
            name: decode(name),
            kind: (*kind).into(),
            domain: domain.into(),
        })
    })
}

/// `None` for a printer that is not reached by IPP.
pub(crate) fn device(uri: &str) -> Option<Device> {
    if uri.starts_with("implicitclass:") {
        return Some(Device::PerJob);
    }
    let parts = split(uri)?;
    let host = parts.host.as_str();
    if parts.scheme == "dnssd" {
        return service(host);
    }
    let tls = match parts.scheme.as_str() {
        "ipp" => false,
        "ipps" => true,
        _ => return None,
    };
    if let Some(found) = service(host) {
        return Some(found);
    }
    let resource = if parts.path.is_empty() {
        "/"
    } else {
        parts.path
    };
    let host = decode(host);
    (plain(&host) && plain(resource)).then(|| {
        Device::At(Target {
            tls,
            host,
            port: parts.port.unwrap_or(631),
            resource: resource.into(),
        })
    })
}

/// Nothing that could end a header or a request line.
pub(crate) fn plain(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())
}

/// The destination cups-browsed noted for job `job`, from the queue's
/// `cups-browsed-dest-printer-default`: the job's number, then the destination's address.
/// Without a job, the last one's.
pub(crate) fn chosen(noted: &str, job: Option<i32>) -> Option<&str> {
    let mut words = noted
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\\')
        .filter(|w| !w.is_empty());
    let noted: i32 = words.next()?.parse().ok()?;
    if job.is_some_and(|job| job != noted) {
        return None;
    }
    words.next().filter(|w| w.contains("://"))
}

/// The value of a TXT record that says something.
pub(crate) fn txt<'a>(service: &'a Service, key: &str) -> Option<&'a str> {
    service.value(key).filter(|v| !v.is_empty())
}

/// Where the service answers, when what it says can stand in a request.
pub(crate) fn target(service: &Service) -> Option<Target> {
    // A link-local address needs the interface's name, which the host name carries with it.
    let host = if service.address.starts_with("fe80:") {
        &service.host
    } else {
        &service.address
    };
    let resource = format!("/{}", txt(service, "rp")?.trim_start_matches('/'));
    (plain(host) && plain(&resource)).then(|| Target {
        tls: service.kind.starts_with("_ipps"),
        host: host.clone(),
        port: service.port,
        resource,
    })
}

/// Asks Avahi about one service, on any interface.
pub(crate) async fn lookup(
    connection: &zbus::Connection,
    name: &str,
    kind: &str,
    domain: &str,
) -> zbus::Result<Service> {
    let ask = |family| mdns::resolve(connection, (ANY, family), (name, kind, domain), family);
    // CUPS finds older printers by their IPv4 address, so that one is wanted, for the two to
    // be known as one. Asked over IPv4 too: over any, Avahi may wait on IPv6 for an address that
    // is not told there. A printer that has none is asked for any.
    match ask(IPV4).await {
        Ok(found) => Ok(found),
        Err(_) => ask(ANY).await,
    }
}

/// A connection to the bus Avahi is on. `None` for [`Bus::Off`].
pub(crate) async fn connect(bus: &Bus) -> Option<zbus::Connection> {
    match bus {
        Bus::Address(address) => mdns::connect(Some(address)).await,
        Bus::System => mdns::connect(None).await,
        Bus::Off => None,
    }
}

/// Asks Avahi, on the system's bus, where a service is.
pub(crate) fn resolve(bus: &Bus, name: &str, kind: &str, domain: &str) -> Option<Target> {
    zruntime::block_on(async {
        let connection = connect(bus).await?;
        target(&lookup(&connection, name, kind, domain).await.ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tls: bool, host: &str, port: u16, resource: &str) -> Option<Device> {
        Some(Device::At(Target {
            tls,
            host: host.into(),
            port,
            resource: resource.into(),
        }))
    }

    #[test]
    fn device_addresses() {
        assert_eq!(
            device("ipp://desk.example/ipp/print"),
            at(false, "desk.example", 631, "/ipp/print")
        );
        assert_eq!(
            device("ipps://user@10.0.0.9:443/ipp?waitjob=false"),
            at(true, "10.0.0.9", 443, "/ipp")
        );
        assert_eq!(
            device("dnssd://Hall%20Laser._ipps._tcp.local/"),
            Some(Device::Service {
                name: "Hall Laser".into(),
                kind: "_ipps._tcp".into(),
                domain: "local".into(),
            })
        );
        assert_eq!(device("socket://desk.example:9100"), None);
    }
}
