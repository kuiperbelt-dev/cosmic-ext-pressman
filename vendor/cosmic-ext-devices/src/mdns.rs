//! Asking Avahi, over D-Bus, what is announced on the network. Where Avahi is not installed or
//! not running, nothing is announced and no call here says more than that.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use futures_util::StreamExt;

const AVAHI: &str = "org.freedesktop.Avahi";
const SERVER: &str = "org.freedesktop.Avahi.Server";
const BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
/// Where services are looked for.
const DOMAIN: &str = "local";
/// How long one call to Avahi has.
const CALL: Duration = Duration::from_secs(5);
/// More services than this are not looked into by [`snapshot`].
const MOST: usize = 500;
/// As many are asked about at once. The bus refuses more than 128 open calls of one program.
const AT_ONCE: usize = 64;

/// Avahi's numbers for the address families, and for any interface or family.
pub const IPV4: i32 = 0;
pub const ANY: i32 = -1;

/// What Avahi says about a service.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    /// Such as `_ipp._tcp`.
    pub kind: String,
    pub host: String,
    pub address: String,
    pub port: u16,
    pub txt: Vec<(String, String)>,
    /// This machine announces it.
    pub local: bool,
}

impl Service {
    /// The value of a TXT record, whose names are not told apart by case.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.txt
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

/// A connection to the bus Avahi is on, the system's unless an address is given, with a limit
/// on every call. `None` when there is no such bus.
pub async fn connect(address: Option<&str>) -> Option<zbus::Connection> {
    let builder = match address {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::system(),
    };
    builder.method_timeout(CALL).build().await.ok()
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

/// Asks about one service on `interface`, heard over `protocol`, for an address of `family`.
pub async fn resolve(
    connection: &zbus::Connection,
    (interface, protocol): (i32, i32),
    (name, kind, domain): (&str, &str, &str),
    family: i32,
) -> zbus::Result<Service> {
    let asked = (interface, protocol, name, kind, domain, family, 0u32);
    let found: Resolved = connection
        .call_method(Some(AVAHI), "/", Some(SERVER), "ResolveService", &asked)
        .await?
        .body()
        .deserialize()?;
    let txt = found
        .9
        .iter()
        .filter_map(|t| std::str::from_utf8(t).ok())
        .filter_map(|t| t.split_once('='))
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    Ok(Service {
        name: found.2,
        kind: found.3,
        host: found.5,
        address: found.7,
        port: found.8,
        txt,
        // AVAHI_LOOKUP_RESULT_LOCAL.
        local: found.10 & 8 != 0,
    })
}

/// A service a browser has heard of, not yet resolved.
#[derive(Debug, Clone)]
pub struct Item {
    pub interface: i32,
    pub protocol: i32,
    pub name: String,
    pub kind: String,
    pub domain: String,
}

#[derive(Debug, Clone)]
pub enum Heard {
    New(Item),
    /// One of the kinds has told all that is known of it for now, or cannot be listened to.
    Done,
}

/// Listens for services of some kinds. It ends when the connection is closed.
pub struct Browser(zbus::MessageStream);

impl Browser {
    pub async fn new(connection: &zbus::Connection, kinds: &[&str]) -> zbus::Result<Browser> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(BROWSER)
            .build()?;
        // Taken before asking, so that nothing is announced unheard.
        let signals = zbus::MessageStream::for_match_rule(
            rule,
            connection,
            std::num::NonZeroUsize::new(1024),
        )
        .await?;
        for kind in kinds {
            let asked = (ANY, ANY, kind, DOMAIN, 0u32);
            connection
                .call_method(Some(AVAHI), "/", Some(SERVER), "ServiceBrowserNew", &asked)
                .await?;
        }
        Ok(Browser(signals))
    }

    /// The next news, waiting as long as it takes.
    pub async fn next(&mut self) -> Option<Heard> {
        while let Some(Ok(signal)) = self.0.next().await {
            match signal.header().member().map(|m| m.as_str()) {
                Some("AllForNow" | "Failure") => return Some(Heard::Done),
                Some("ItemNew") => {}
                _ => continue,
            }
            let body = signal.body();
            let Ok((interface, protocol, name, kind, domain, _)) =
                body.deserialize::<(i32, i32, String, String, String, u32)>()
            else {
                continue;
            };
            return Some(Heard::New(Item {
                interface,
                protocol,
                name,
                kind,
                domain,
            }));
        }
        None
    }
}

enum News {
    Item(Item),
    Done,
    /// The answer about the item of this number.
    Resolved(usize, Option<Service>),
    Deaf,
}

/// Everything of `kinds` that is announced now, resolved once for each interface and protocol it
/// is heard on, in the order of `kinds`. It ends when Avahi has told all it knows, after
/// `patience` at the latest. `bus` is as for [`connect`].
pub fn snapshot(bus: Option<&str>, kinds: &[&str], patience: Duration) -> Vec<Service> {
    let until = Instant::now() + patience;
    let Some(connection) = zruntime::block_on(connect(bus)) else {
        return Vec::new();
    };
    let (news, heard) = mpsc::channel();
    let (listening, to) = (connection.clone(), news.clone());
    let asked: Vec<String> = kinds.iter().map(|k| (*k).to_owned()).collect();
    thread::spawn(move || {
        zruntime::block_on(async {
            let kinds: Vec<&str> = asked.iter().map(String::as_str).collect();
            let Ok(mut browser) = Browser::new(&listening, &kinds).await else {
                let _ = to.send(News::Deaf);
                return;
            };
            while let Some(said) = browser.next().await {
                let said = match said {
                    Heard::New(item) => News::Item(item),
                    Heard::Done => News::Done,
                };
                if to.send(said).is_err() {
                    break;
                }
            }
        });
    });
    let mut found: Vec<(usize, usize, Service)> = Vec::new();
    let (mut done, mut items, mut waiting) = (0, 0, 0);
    let mut queue: VecDeque<(usize, Item)> = VecDeque::new();
    loop {
        while waiting < AT_ONCE
            && let Some((number, item)) = queue.pop_front()
        {
            waiting += 1;
            let (connection, to) = (connection.clone(), news.clone());
            thread::spawn(move || {
                let on = (item.interface, item.protocol);
                let service = (&*item.name, &*item.kind, &*item.domain);
                let answer = zruntime::block_on(resolve(&connection, on, service, ANY));
                let _ = to.send(News::Resolved(number, answer.ok()));
            });
        }
        if done >= kinds.len() && waiting == 0 {
            break;
        }
        let left = until.saturating_duration_since(Instant::now());
        let Ok(said) = heard.recv_timeout(left) else {
            break;
        };
        match said {
            News::Item(item) if items < MOST => {
                queue.push_back((items, item));
                items += 1;
            }
            News::Item(_) => {}
            News::Done => done += 1,
            News::Resolved(number, service) => {
                waiting -= 1;
                if let Some(service) = service {
                    let kind = kinds.iter().position(|k| *k == service.kind);
                    found.push((kind.unwrap_or(kinds.len()), number, service));
                }
            }
            News::Deaf => break,
        }
    }
    // Ends the listening and whatever is still being asked.
    let _ = zruntime::block_on(connection.close());
    found.sort_by_key(|(kind, number, _)| (*kind, *number));
    found.into_iter().map(|(_, _, service)| service).collect()
}
