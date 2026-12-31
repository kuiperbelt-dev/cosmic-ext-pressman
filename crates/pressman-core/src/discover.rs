//! Looking for printers to add: what CUPS's backends find, and what Avahi hears announced.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use cosmic_ext_devices::mdns::{Browser, Heard, Item, Service};
use ipp::attribute::IppAttributeGroup;
use ipp::model::DelimiterTag;
use ipp::value::IppValue;

use crate::address;
use crate::client::Client;
use crate::error::Error;
use crate::found::{Connection, Found, Sighting, clean, host_of, list, web};
use crate::identity::Identity;
use crate::parse;
use crate::watch::Bus;
use crate::wire::{self, Request, code};

/// How long announcements are listened for.
const LISTEN: Duration = Duration::from_secs(10);
/// How long after one look at the USB ports the next begins.
const USB_AGAIN: Duration = Duration::from_secs(3);
/// How long CUPS's network backends get.
const BACKENDS: i32 = 10;
/// More services than this are not looked into.
const MOST: usize = 200;

/// Whether the print server's own search, which also covers the USB ports, was had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerSearch {
    Done,
    /// It is for administrators; only announced printers are listed.
    NotAllowed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Everything found so far; it replaces the list given before.
    Found(Vec<Found>),
    Finished(ServerSearch),
}

enum Message {
    Seen(Box<Sighting>),
    Server(ServerSearch),
    Stop,
}

/// A search under way. Dropping it stops it.
pub struct Discovery {
    progress: Receiver<Progress>,
    stop: Sender<Message>,
}

impl Discovery {
    /// The next news, `None` when there is none within `wait` or the search is over.
    pub fn next(&self, wait: Duration) -> Option<Progress> {
        self.progress.recv_timeout(wait).ok()
    }

    /// No more news comes. The server may take a few seconds more to end its own search.
    pub fn stop(&self) {
        let _ = self.stop.send(Message::Stop);
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A printer set up, as far as its address tells what it is.
pub(crate) fn queue_identity(address: &str, bus: &Bus) -> Identity {
    let mut identity = Identity::default();
    identity.address(address);
    if let Some(address::Device::Service { name, kind, domain }) = address::device(address)
        && let Some(target) = address::resolve(bus, &name, &kind, &domain)
    {
        identity.endpoint(&target.host, target.port, &target.resource);
    }
    identity
}

/// What CUPS says about one device; `None` for its placeholders and for fax queues.
fn from_server(group: &IppAttributeGroup) -> Option<Sighting> {
    let uri = parse::string(group, "device-uri")?;
    let scheme = uri.split_once("://")?.0;
    if !["ipp", "ipps", "dnssd", "usb", "socket", "lpd"].contains(&scheme)
        || uri.contains("faxout")
        || uri.len() > 1024
    {
        return None;
    }
    let text = |name| {
        parse::string(group, name)
            .map(|v| clean(&v))
            .filter(|v| !v.is_empty() && v != "Unknown")
    };
    let mut identity = Identity::default();
    identity.address(&uri);
    let device_id = parse::string(group, "device-id").unwrap_or_default();
    for (key, value) in device_id.split(';').filter_map(|p| p.split_once(':')) {
        match key.trim() {
            "SN" | "SERN" | "SERIALNUMBER" => identity.serial(value),
            "UUID" => identity.uuid(value),
            "MDL" | "MODEL" => identity.model(value),
            _ => {}
        }
    }
    let model = text("device-make-and-model");
    let info = text("device-info");
    if let Some(model) = &model
        && !device_id.contains("MDL:")
        && !device_id.contains("MODEL:")
    {
        identity.model(model);
    }
    let connection = if scheme == "usb" {
        Connection::Usb
    } else if uri.contains("/printers/") {
        Connection::Shared {
            host: clean(&host_of(&uri)),
        }
    } else if scheme == "dnssd" && (uri.contains("/cups?") || uri.ends_with("/cups")) {
        // How CUPS marks another computer's shared queue; the announcement names the host.
        Connection::Shared {
            host: String::new(),
        }
    } else {
        Connection::Network
    };
    Some(Sighting {
        identity,
        name_rank: if info.is_some() { 1 } else { 3 },
        found: Found {
            name: info.or_else(|| model.clone())?,
            model,
            connection,
            address: uri,
            location: text("device-location"),
            ..Found::default()
        },
    })
}

/// `name` as it stands in the host part of an address.
fn encode(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The device address of an announced service, which holds when the printer's IP address
/// changes.
fn service_address(tls: bool, name: &str, kind: &str) -> String {
    let scheme = if tls { "ipps" } else { "ipp" };
    format!("{scheme}://{}.{kind}.local/", encode(name))
}

/// The address to store for the printer at `host` that calls itself `name`, when an
/// announcement of that name is its own: the same UUID, or without one the same host.
pub(crate) fn announced_address(
    bus: &Bus,
    name: &str,
    uuid: Option<&str>,
    host: &str,
) -> Option<String> {
    let said = |id: &str| id.trim_start_matches("urn:uuid:").to_ascii_lowercase();
    let same = |a: &str| {
        a.trim_end_matches('.')
            .eq_ignore_ascii_case(host.trim_end_matches('.'))
    };
    zruntime::block_on(async {
        let connection = address::connect(bus).await?;
        for kind in ["_ipps._tcp", "_ipp._tcp"] {
            let Ok(service) = address::lookup(&connection, name, kind, "local").await else {
                continue;
            };
            let its_own = match (uuid, address::txt(&service, "UUID")) {
                (Some(a), Some(b)) => said(a) == said(b),
                _ => same(&service.address) || same(&service.host),
            };
            // One of this computer's own shared queues is no printer to add.
            if its_own && !service.local {
                return Some(service_address(kind.starts_with("_ipps"), name, kind));
            }
        }
        None
    })
}

/// An announced printer. `None` for this computer's own shared queues.
fn announced(service: &Service) -> Option<Sighting> {
    let target = address::target(service)?;
    let shared = target.is_a_queue();
    if shared && service.local {
        return None;
    }
    let mut identity = Identity::default();
    identity.service(&service.name);
    if !shared {
        if let Some(uuid) = address::txt(service, "UUID") {
            identity.uuid(uuid);
        }
        identity.endpoint(&target.host, target.port, &target.resource);
    }
    let txt = |key| address::txt(service, key);
    let text = |key| txt(key).map(clean).filter(|v| !v.is_empty());
    let model =
        text("ty").or_else(|| text("product").map(|p| p.trim_matches(['(', ')']).to_owned()));
    if let Some(model) = &model {
        identity.model(model);
    }
    let said = |key| txt(key).map(|v| v.eq_ignore_ascii_case("T"));
    let address = service_address(target.tls, &service.name, &service.kind);
    identity.address(&address);
    Some(Sighting {
        identity,
        name_rank: 0,
        found: Found {
            name: clean(&service.name),
            model,
            connection: if shared {
                Connection::Shared {
                    host: clean(&service.host),
                }
            } else {
                Connection::Network
            },
            address,
            location: text("note"),
            color: said("Color"),
            two_sided: said("Duplex"),
            scans: said("Scan"),
            fax: said("Fax"),
            web_page: txt("adminurl").and_then(web),
            ..Found::default()
        },
    })
}

impl Client {
    /// What the announcements of the printers set up say they can do, by queue: whether each
    /// scans and whether it faxes. Only a queue whose address names an announced service has one.
    pub fn announced(&self, bus: &Bus) -> Result<BTreeMap<String, (bool, bool)>, Error> {
        let printers = self.printers()?;
        Ok(zruntime::block_on(async {
            let mut said = BTreeMap::new();
            let Some(connection) = address::connect(bus).await else {
                return said;
            };
            for printer in printers {
                let at = printer.address.as_deref().and_then(address::device);
                let Some(address::Device::Service { name, kind, domain }) = at else {
                    continue;
                };
                let Ok(service) = address::lookup(&connection, &name, &kind, &domain).await else {
                    continue;
                };
                let yes =
                    |key| address::txt(&service, key).is_some_and(|v| v.eq_ignore_ascii_case("T"));
                said.insert(printer.name, (yes("Scan"), yes("Fax")));
            }
            said
        }))
    }

    /// One CUPS-Get-Devices, limited to or without the USB ports.
    fn devices(&self, which: &str, news: &Sender<Message>) -> Result<(), Error> {
        let mut request = Request::new(code::CUPS_GET_DEVICES)?;
        request.user(self.user())?;
        request.requested(&[
            "device-uri",
            "device-id",
            "device-info",
            "device-make-and-model",
            "device-location",
        ])?;
        request.attribute("timeout", IppValue::Integer(BACKENDS))?;
        request.attribute(which, wire::name_value("usb")?)?;
        match self.send(request, "/") {
            Ok(answer) => {
                for group in answer.groups(DelimiterTag::PrinterAttributes) {
                    if let Some(sighting) = from_server(group) {
                        let _ = news.send(Message::Seen(Box::new(sighting)));
                    }
                }
                Ok(())
            }
            // How CUPS says it found none.
            Err(Error::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Whether a document is on a printer that hangs on a USB port.
    fn printing_on_usb(&self) -> Result<bool, Error> {
        for printer in self.printers()? {
            let usb = printer.address.is_some_and(|a| a.starts_with("usb:"));
            if usb && self.printing(&printer.name)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Starts looking for printers. It takes some 10 seconds, and up to 20 where the server's
    /// backends are slow; what is found is told as it comes. `bus` is where Avahi is. After
    /// [`Progress::Finished`] the USB ports are looked at again until the search is stopped, so
    /// more may be found, but not while a document is printing on one of them.
    pub fn discover(&self, bus: Bus) -> Discovery {
        let (news, seen) = mpsc::channel();
        let (tell, progress) = mpsc::channel();

        let (client, to) = (self.clone(), news.clone());
        let (end_usb, usb_ended) = mpsc::channel::<()>();
        thread::spawn(move || {
            let result = client
                .devices("include-schemes", &to)
                .and_then(|()| client.devices("exclude-schemes", &to));
            let _ = to.send(Message::Server(match result {
                Ok(()) => ServerSearch::Done,
                Err(Error::NotAllowed) => ServerSearch::NotAllowed,
                Err(_) => ServerSearch::Failed,
            }));
            // A printer plugged in now shows up while the list is being looked at.
            while result.is_ok()
                && usb_ended.recv_timeout(USB_AGAIN) == Err(mpsc::RecvTimeoutError::Timeout)
            {
                // Asking the ports may disturb a printer on one that is at work.
                match client.printing_on_usb() {
                    Ok(true) => {}
                    Ok(false) if client.devices("include-schemes", &to).is_ok() => {}
                    _ => break,
                }
            }
        });

        let listener = browse(bus.clone(), news.clone());
        let client = self.clone();
        thread::spawn(move || {
            collect(&client, &bus, seen, &tell, listener);
            drop(end_usb);
        });
        Discovery {
            progress,
            stop: news,
        }
    }
}

/// Listens to Avahi until `end` is dropped or sent to, or [`LISTEN`] has passed.
struct Listener {
    end: Sender<()>,
    thread: thread::JoinHandle<()>,
}

fn browse(bus: Bus, news: Sender<Message>) -> Listener {
    let (end, ended) = mpsc::channel::<()>();
    let thread = thread::spawn(move || {
        let Some(connection) = zruntime::block_on(address::connect(&bus)) else {
            return;
        };
        let kinds = ["_ipps._tcp", "_ipp._tcp"];
        let Ok(mut browser) = zruntime::block_on(Browser::new(&connection, &kinds)) else {
            return;
        };
        let closer = connection.clone();
        let timer = thread::spawn(move || {
            let _ = ended.recv_timeout(LISTEN);
            let _ = zruntime::block_on(closer.close());
        });
        let mut asked = BTreeSet::new();
        let mut lookups = Vec::new();
        while let Some(said) = zruntime::block_on(browser.next()) {
            let Heard::New(Item {
                name, kind, domain, ..
            }) = said
            else {
                continue;
            };
            if asked.len() >= MOST || !asked.insert((name.clone(), kind.clone())) {
                continue;
            }
            let (connection, news) = (connection.clone(), news.clone());
            lookups.push(thread::spawn(move || {
                let found = zruntime::block_on(address::lookup(&connection, &name, &kind, &domain));
                if let Some(sighting) = found.ok().as_ref().and_then(announced) {
                    let _ = news.send(Message::Seen(Box::new(sighting)));
                }
            }));
        }
        for lookup in lookups {
            let _ = lookup.join();
        }
        let _ = timer.join();
    });
    Listener { end, thread }
}

fn collect(
    client: &Client,
    bus: &Bus,
    seen: Receiver<Message>,
    tell: &Sender<Progress>,
    listener: Listener,
) {
    let queues: Vec<(String, Identity)> = client
        .saved_printers()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| Some((p.name, queue_identity(&p.address?, bus))))
        .collect();
    let mut sightings = Vec::new();
    let mut told = Vec::new();
    let mut server = None;
    let mut finished = false;
    loop {
        match seen.recv_timeout(Duration::from_millis(100)) {
            Ok(Message::Seen(sighting)) => {
                // The same ports answer the same way over and over.
                if !sightings
                    .iter()
                    .any(|s: &Sighting| s.found == sighting.found)
                {
                    sightings.push(*sighting);
                }
                let now = list(&sightings, &queues);
                if now != told {
                    told = now;
                    if tell.send(Progress::Found(told.clone())).is_err() {
                        break;
                    }
                }
            }
            Ok(Message::Server(result)) => server = Some(result),
            Ok(Message::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(result) = server
                    && !finished
                    && listener.thread.is_finished()
                {
                    finished = true;
                    if tell.send(Progress::Finished(result)).is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = listener.end.send(());
}
