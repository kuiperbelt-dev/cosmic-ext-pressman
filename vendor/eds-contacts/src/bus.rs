//! Every D-Bus call the crate makes goes through [`call`] or `write_call`. `call` has a time limit and
//! a read-only list of method names; nothing that writes is on it. The only writes are the three card
//! calls of `write_call`, built with the `write` feature, which always pass the fail-on-conflict flag: no
//! caller can choose a flag, so the flags that overwrite the server (0) or silently drop the edit (4)
//! cannot be sent.

use std::time::Duration;

use async_io::Timer;
use futures_lite::future;
use zbus::zvariant::DynamicType;
use zbus::{Connection, Message};

/// The method names this crate may call. Reading, opening, closing and asking a book to resync.
pub(crate) const READ_ONLY_CALLS: &[&str] = &[
    // org.freedesktop.DBus
    "ListNames",
    "ListActivatableNames",
    "GetNameOwner",
    // Properties
    "Get",
    // The source registry
    "GetManagedObjects",
    // The address book factory, a book and a view
    "OpenAddressBook",
    "Open",
    "Close",
    "Refresh",
    "GetContact",
    "GetView",
    "SetFlags",
    "Start",
    "Stop",
];

pub(crate) const DBUS: (&str, &str, &str) = (
    "org.freedesktop.DBus",
    "/org/freedesktop/DBus",
    "org.freedesktop.DBus",
);

/// Why a call produced no answer. Carries a code, never EDS's own text, which can name a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    Timeout,
    /// A D-Bus error name or a short word for a local failure.
    Code(String),
}

impl Failure {
    pub(crate) fn code(&self) -> String {
        match self {
            Failure::Timeout => "timeout".into(),
            Failure::Code(c) => c.clone(),
        }
    }
}

impl From<zbus::Error> for Failure {
    fn from(e: zbus::Error) -> Self {
        Failure::Code(error_code(&e))
    }
}

/// The error's type as a short code. D-Bus error names are fixed identifiers; their messages are dropped.
pub(crate) fn error_code(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, _, _) => sanitize(name.as_str()),
        zbus::Error::InputOutput(_) => "io".into(),
        zbus::Error::Address(_) => "address".into(),
        zbus::Error::NameTaken => "name-taken".into(),
        zbus::Error::Unsupported => "unsupported".into(),
        zbus::Error::FDO(f) => sanitize(&format!("fdo.{}", fdo_name(f))),
        zbus::Error::Variant(_) | zbus::Error::InvalidReply | zbus::Error::InterfaceNotFound => {
            "decode".into()
        }
        _ => "other".into(),
    }
}

fn fdo_name(f: &zbus::fdo::Error) -> String {
    format!("{f:?}")
        .split(['(', ' '])
        .next()
        .unwrap_or("")
        .to_string()
}

/// Keeps what an error name may legitimately contain, and at most 96 characters.
pub(crate) fn sanitize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(96)
        .collect()
}

pub(crate) async fn with_timeout<T>(
    limit: Duration,
    fut: impl std::future::Future<Output = T>,
) -> Result<T, Failure> {
    future::or(async { Ok(fut.await) }, async {
        Timer::after(limit).await;
        Err(Failure::Timeout)
    })
    .await
}

pub(crate) async fn call<B>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    member: &str,
    body: &B,
    limit: Duration,
) -> Result<Message, Failure>
where
    B: serde::ser::Serialize + DynamicType,
{
    assert!(
        READ_ONLY_CALLS.contains(&member),
        "{member} is not a read-only call"
    );
    let reply = with_timeout(
        limit,
        conn.call_method(Some(dest), path, Some(iface), member, body),
    )
    .await??;
    Ok(reply)
}

/// The flag that makes EDS refuse a write when the server's card is newer than the one we hold.
#[cfg(feature = "write")]
const FAIL_ON_CONFLICT: u32 = 1;

/// A card write.
#[cfg(feature = "write")]
pub(crate) enum CardWrite<'a> {
    Create(&'a str),
    Modify(&'a str),
    /// By UID.
    Remove(&'a str),
    /// Several cards, by UID, in one call.
    RemoveAll(&'a [&'a str]),
}

#[cfg(feature = "write")]
pub(crate) async fn write_call(
    conn: &Connection,
    dest: &str,
    path: &str,
    write: CardWrite<'_>,
    limit: Duration,
) -> Result<(), Failure> {
    let (member, items) = match write {
        CardWrite::Create(c) => ("CreateContacts", vec![c]),
        CardWrite::Modify(c) => ("ModifyContacts", vec![c]),
        CardWrite::Remove(u) => ("RemoveContacts", vec![u]),
        CardWrite::RemoveAll(u) => ("RemoveContacts", u.to_vec()),
    };
    with_timeout(
        limit,
        conn.call_method(
            Some(dest),
            path,
            Some("org.gnome.evolution.dataserver.AddressBook"),
            member,
            &(items, FAIL_ON_CONFLICT),
        ),
    )
    .await??;
    Ok(())
}

/// A property of an object, with the answer decoded as `T`.
pub(crate) async fn get_property<T>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    limit: Duration,
) -> Result<T, Failure>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
{
    let reply = call(
        conn,
        dest,
        path,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(iface, name),
        limit,
    )
    .await?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize()?;
    T::try_from(value).map_err(|_| Failure::Code("decode".into()))
}
