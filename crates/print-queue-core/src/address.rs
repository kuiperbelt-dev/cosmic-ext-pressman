//! Where a queue's printer is, from the queue's device address.

use std::time::Duration;

use crate::watch::Bus;

/// How long the resolver has for one name.
const RESOLVE: Duration = Duration::from_secs(5);
const LOOKUP: &str = "org.freedesktop.Avahi";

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

fn decode(text: &str) -> String {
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
    let (scheme, rest) = uri.split_once(':')?;
    if scheme == "implicitclass" {
        return Some(Device::PerJob);
    }
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    if scheme == "dnssd" {
        return service(authority);
    }
    let tls = match scheme {
        "ipp" => false,
        "ipps" => true,
        _ => return None,
    };
    if let Some(found) = service(authority) {
        return Some(found);
    }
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
        Some(p) => p.parse().ok()?,
        None => 631,
    };
    let path = path.split('?').next().unwrap_or("");
    let resource = if path.is_empty() { "/" } else { path };
    let host = decode(host);
    // Nothing that could end a header or a request line.
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    (plain(&host) && plain(resource)).then(|| {
        Device::At(Target {
            tls,
            host,
            port,
            resource: resource.into(),
        })
    })
}

/// The destination cups-browsed noted for job `job`, from the queue's
/// `cups-browsed-dest-printer-default`: the job's number, then the destination's address.
pub(crate) fn chosen(noted: &str, job: i32) -> Option<&str> {
    let mut words = noted
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\\')
        .filter(|w| !w.is_empty());
    if words.next()?.parse() != Ok(job) {
        return None;
    }
    words.next().filter(|w| w.contains("://"))
}

type Resolved = (
    i32,
    i32,
    String,
    String,
    String,
    String,
    i32,
    String,
    u16,
    Vec<Vec<u8>>,
    u32,
);

/// Asks Avahi, on the system's bus, where a service is.
pub(crate) fn resolve(bus: &Bus, name: &str, kind: &str, domain: &str) -> Option<Target> {
    let builder = match bus {
        Bus::Address(address) => zbus::connection::Builder::address(address.as_str()),
        Bus::System | Bus::Off => zbus::connection::Builder::system(),
    };
    let found: Resolved = zruntime::block_on(async {
        let connection = builder.method_timeout(RESOLVE).build().await?;
        // Any interface, any protocol.
        let asked = (-1i32, -1i32, name, kind, domain, -1i32, 0u32);
        connection
            .call_method(
                Some(LOOKUP),
                "/",
                Some("org.freedesktop.Avahi.Server"),
                "ResolveService",
                &asked,
            )
            .await?
            .body()
            .deserialize::<Resolved>()
    })
    .ok()?;
    let (host, address, port, txt) = (found.5, found.7, found.8, found.9);
    // A link-local address needs the interface's name, which the host name carries with it.
    let host = if address.starts_with("fe80:") {
        host
    } else {
        address
    };
    let path = txt
        .iter()
        .filter_map(|t| std::str::from_utf8(t).ok())
        .find_map(|t| t.strip_prefix("rp="))?;
    let resource = format!("/{}", path.trim_start_matches('/'));
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
    (plain(&host) && plain(&resource)).then(|| Target {
        tls: kind.starts_with("_ipps"),
        host,
        port,
        resource,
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

    fn looked_up(name: &str, kind: &str) -> Option<Device> {
        Some(Device::Service {
            name: name.into(),
            kind: kind.into(),
            domain: "local".into(),
        })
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
            device("ipp://[fd00::5]:8631"),
            at(false, "fd00::5", 8631, "/")
        );
        assert_eq!(
            device("dnssd://Hall%20Laser%202._ipp._tcp.local/?uuid=1234"),
            looked_up("Hall Laser 2", "_ipp._tcp")
        );
        assert_eq!(
            device("ipps://Hall%20Laser._ipps._tcp.local/"),
            looked_up("Hall Laser", "_ipps._tcp")
        );
        assert_eq!(device("implicitclass://hall/"), Some(Device::PerJob));
        for other in [
            "socket://desk.example:9100",
            "usb://Maker/Model",
            "lpd://desk.example/queue",
            "dnssd://Hall._pdl-datastream._tcp.local/",
            "ipp://desk.example:port/",
            "ipp://bad%0Ahost/",
            "file:/dev/null",
            "",
        ] {
            assert_eq!(device(other), None, "{other}");
        }
    }

    #[test]
    fn queues_of_other_servers_are_told_apart() {
        let queue = |uri| match device(uri) {
            Some(Device::At(t)) => t.is_a_queue(),
            _ => panic!("{uri}"),
        };
        assert!(queue("ipp://server/printers/hall"));
        assert!(queue("ipp://server/classes/all"));
        assert!(!queue("ipp://printer/ipp/print"));
    }

    #[test]
    fn the_destination_of_this_job_only() {
        let noted = "\"12 ipps://desk.example:631/ipp/print image/urf 600dpi\"";
        assert_eq!(chosen(noted, 12), Some("ipps://desk.example:631/ipp/print"));
        assert_eq!(chosen(noted, 13), None);
        assert_eq!(chosen("12 NO_DEST_FOUND", 12), None);
        assert_eq!(chosen("", 12), None);
    }

    struct Daemon(std::process::Child);

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Avahi's lookup, knowing one printer.
    struct MadeUpAvahi;

    #[zbus::interface(name = "org.freedesktop.Avahi.Server")]
    impl MadeUpAvahi {
        #[allow(clippy::too_many_arguments)]
        fn resolve_service(
            &self,
            _interface: i32,
            _protocol: i32,
            name: String,
            kind: String,
            domain: String,
            _address_protocol: i32,
            _flags: u32,
        ) -> zbus::fdo::Result<Resolved> {
            if name != "Hall Laser" {
                return Err(zbus::fdo::Error::Failed("no such service".into()));
            }
            let txt = vec![b"txtvers=1".to_vec(), b"rp=ipp/print".to_vec()];
            let host = "hall.local".into();
            let address = "192.0.2.7".into();
            Ok((2, 0, name, kind, domain, host, 0, address, 8631, txt, 0))
        }
    }

    #[test]
    fn a_service_is_looked_up_on_the_bus() {
        use std::io::BufRead;
        let mut daemon = Daemon(
            std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .arg("--address=unix:tmpdir=/tmp")
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut address = String::new();
        std::io::BufReader::new(daemon.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim();
        let _avahi = zruntime::block_on(async {
            zbus::connection::Builder::address(address)
                .serve_at("/", MadeUpAvahi)
                .name(LOOKUP)
                .build()
                .await
        })
        .unwrap();
        let bus = Bus::Address(address.into());
        assert_eq!(
            resolve(&bus, "Hall Laser", "_ipps._tcp", "local"),
            Some(Target {
                tls: true,
                host: "192.0.2.7".into(),
                port: 8631,
                resource: "/ipp/print".into(),
            })
        );
        assert_eq!(resolve(&bus, "Other", "_ipp._tcp", "local"), None);
    }
}
