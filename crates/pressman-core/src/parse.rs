//! Printers and jobs from IPP attribute groups.

use ipp::attribute::IppAttributeGroup;
use ipp::value::IppValue;

use crate::kind::{Hints, Kind, Machine, Marks, classify, machine, marks};
use crate::messages::{Says, says};
use crate::model::{Job, JobState, Operations, Printer, PrinterState, Supply};

pub(crate) const PRINTER_ATTRIBUTES: &[&str] = &[
    "printer-name",
    "printer-info",
    "printer-location",
    "printer-state",
    "printer-state-reasons",
    "printer-state-message",
    "operations-supported",
    "marker-names",
    "marker-types",
    "marker-colors",
    "marker-levels",
    "marker-low-levels",
    "marker-high-levels",
    "media-default",
    "media-supported",
    "printer-type",
    "printer-make-and-model",
    "device-uri",
    "printer-is-temporary",
    "media-source-supported",
    "output-bin-supported",
    "document-format-supported",
];

pub(crate) const JOB_ATTRIBUTES: &[&str] = &[
    "job-id",
    "job-printer-uri",
    "job-name",
    "job-originating-user-name",
    "job-state",
    "job-state-reasons",
    "job-priority",
    "job-k-octets",
    "job-media-sheets-completed",
    "job-impressions-completed",
    "copies",
    "time-at-creation",
    "time-at-completed",
    "document-format",
    "number-of-documents",
    "job-preserved",
    "job-printer-state-message",
    "sides",
    "number-up",
    "page-ranges",
];

fn values<'a>(group: &'a IppAttributeGroup, name: &str) -> &'a [IppValue] {
    match group.get(name).map(|a| a.value()) {
        Some(IppValue::Array(list)) => list,
        Some(one) => std::slice::from_ref(one),
        None => &[],
    }
}

pub(crate) fn text(value: &IppValue) -> Option<String> {
    match value {
        IppValue::TextWithoutLanguage(t) => Some(t.to_string()),
        IppValue::TextWithLanguage { text, .. } => Some(text.to_string()),
        IppValue::NameWithoutLanguage(n) => Some(n.to_string()),
        IppValue::NameWithLanguage { name, .. } => Some(name.to_string()),
        IppValue::Keyword(k) => Some(k.to_string()),
        IppValue::Uri(u) => Some(u.to_string()),
        IppValue::MimeMediaType(m) => Some(m.to_string()),
        _ => None,
    }
}

pub(crate) fn number(value: &IppValue) -> Option<i32> {
    match value {
        IppValue::Integer(n) | IppValue::Enum(n) => Some(*n),
        _ => None,
    }
}

pub(crate) fn string(group: &IppAttributeGroup, name: &str) -> Option<String> {
    values(group, name).first().and_then(text)
}

pub(crate) fn integer(group: &IppAttributeGroup, name: &str) -> Option<i32> {
    values(group, name).first().and_then(number)
}

pub(crate) fn boolean(group: &IppAttributeGroup, name: &str) -> Option<bool> {
    match values(group, name).first() {
        Some(IppValue::Boolean(b)) => Some(*b),
        _ => None,
    }
}

pub(crate) fn strings(group: &IppAttributeGroup, name: &str) -> Vec<String> {
    values(group, name)
        .iter()
        .filter_map(text)
        .filter(|s| s != "none")
        .collect()
}

/// The queue name at the end of a printer or job-printer address.
fn queue_name(uri: &str) -> String {
    let last = uri.rsplit('/').next().unwrap_or("");
    let mut bytes = Vec::with_capacity(last.len());
    let mut rest = last.as_bytes();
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

fn supplies(group: &IppAttributeGroup) -> Vec<Supply> {
    let nth = |name: &str, i: usize| values(group, name).get(i).and_then(number);
    values(group, "marker-names")
        .iter()
        .enumerate()
        .filter_map(|(i, name)| {
            let name = text(name)?;
            // Negative levels mean the printer does not know.
            let level = nth("marker-levels", i)
                .filter(|l| (0..=100).contains(l))
                .map(|l| l as u8);
            let waste = values(group, "marker-types")
                .get(i)
                .and_then(text)
                .is_some_and(|t| t.starts_with("waste"));
            // A waste container fills up; everything else runs out.
            let low = level.is_some_and(|l| {
                if waste {
                    i32::from(l)
                        >= nth("marker-high-levels", i)
                            .filter(|h| *h < 100)
                            .unwrap_or(90)
                } else {
                    i32::from(l)
                        <= nth("marker-low-levels", i)
                            .filter(|low| *low > 0)
                            .unwrap_or(10)
                }
            });
            let color = values(group, "marker-colors")
                .get(i)
                .and_then(text)
                .filter(|c| {
                    c.len() == 7
                        && c.starts_with('#')
                        && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
                });
            Some(Supply {
                name,
                color,
                level,
                low,
            })
        })
        .collect()
}

fn sort(group: &IppAttributeGroup) -> (Kind, Machine, Option<Marks>) {
    let hints = Hints {
        printer_type: integer(group, "printer-type").map_or(0, |n| n as u32),
        model: &string(group, "printer-make-and-model").unwrap_or_default(),
        device_uri: &string(group, "device-uri").unwrap_or_default(),
        marker_types: &strings(group, "marker-types"),
        media: &strings(group, "media-supported"),
        // One for each of the types, so none may be left out.
        marker_colors: &values(group, "marker-colors")
            .iter()
            .map(|v| text(v).unwrap_or_default())
            .collect::<Vec<_>>(),
        sources: &strings(group, "media-source-supported"),
        bins: &strings(group, "output-bin-supported"),
    };
    let kind = classify(&hints);
    (kind, machine(&hints, kind), marks(&hints))
}

pub(crate) fn printer(group: &IppAttributeGroup) -> Option<Printer> {
    let name = string(group, "printer-name")?;
    let title = string(group, "printer-info").filter(|i| !i.trim().is_empty());
    let message = string(group, "printer-state-message").filter(|m| !m.trim().is_empty());
    let meant = message.as_deref().and_then(says);
    let reasons = strings(group, "printer-state-reasons");
    let (kind, machine, marks) = sort(group);
    let formats = strings(group, "document-format-supported");
    Some(Printer {
        temporary: boolean(group, "printer-is-temporary") == Some(true),
        unreachable: meant == Some(Says::Unreachable),
        connecting: meant == Some(Says::Connecting)
            || reasons
                .iter()
                .any(|r| r.starts_with("connecting-to-device")),
        message: message.filter(|_| !matches!(meant, Some(Says::Connecting | Says::Progress))),
        title: title.unwrap_or_else(|| name.clone()),
        state: match integer(group, "printer-state") {
            Some(4) => PrinterState::Printing,
            Some(5) => PrinterState::Stopped,
            _ => PrinterState::Idle,
        },
        reasons,
        operations: Operations(
            values(group, "operations-supported")
                .iter()
                .filter_map(number)
                .filter_map(|n| u16::try_from(n).ok())
                .collect(),
        ),
        supplies: supplies(group),
        paper: string(group, "media-default"),
        kind,
        machine,
        marks,
        no_pdf: !formats.is_empty() && !formats.iter().any(|f| f == "application/pdf"),
        location: string(group, "printer-location").filter(|l| !l.trim().is_empty()),
        address: string(group, "device-uri")
            .map(|uri| without_secrets(&uri))
            .filter(|a| !a.is_empty()),
        name,
    })
}

/// An address as it can be shown: no user name or password before the host, and no query, which
/// is where a backend's other settings go.
fn without_secrets(uri: &str) -> String {
    let uri = uri.split(['?', '#']).next().unwrap_or_default();
    let Some((scheme, rest)) = uri.split_once("//") else {
        return uri.to_owned();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    format!("{scheme}//{host}{path}")
}

/// Whether the `sides` of a job say both sides; `None` when it does not say.
pub(crate) fn two_sided(group: &IppAttributeGroup) -> Option<bool> {
    string(group, "sides").map(|s| s.starts_with("two-sided"))
}

/// `user` is who the client acts as.
pub(crate) fn job(group: &IppAttributeGroup, user: &str) -> Option<Job> {
    let id = integer(group, "job-id")?;
    let state = match integer(group, "job-state")? {
        3 => JobState::Pending,
        4 => JobState::Held,
        5 => JobState::Processing,
        6 => JobState::Stopped,
        7 => JobState::Canceled,
        8 => JobState::Aborted,
        9 => JobState::Completed,
        _ => return None,
    };
    let owner = string(group, "job-originating-user-name");
    let count = |name| integer(group, name).and_then(|n| u32::try_from(n).ok());
    let pages = count("job-media-sheets-completed").max(count("job-impressions-completed"));
    let time = |name| integer(group, name).filter(|t| *t > 0).map(i64::from);
    Some(Job {
        id,
        printer: string(group, "job-printer-uri")
            .map(|u| queue_name(&u))
            .unwrap_or_default(),
        title: string(group, "job-name"),
        mine: owner.as_deref() == Some(user),
        user: owner,
        state,
        reasons: strings(group, "job-state-reasons"),
        priority: integer(group, "job-priority").unwrap_or(50),
        size_bytes: count("job-k-octets").map(|k| u64::from(k) * 1024),
        pages_done: pages.unwrap_or(0),
        copies: count("copies").unwrap_or(1),
        number_up: count("number-up").unwrap_or(1),
        two_sided: two_sided(group).unwrap_or(false),
        page_ranges: group.get("page-ranges").is_some(),
        created: time("time-at-creation"),
        completed: time("time-at-completed"),
        format: string(group, "document-format"),
        documents: count("number-of-documents").unwrap_or(0),
        file_kept: matches!(
            values(group, "job-preserved").first(),
            Some(IppValue::Boolean(true))
        ),
        message: string(group, "job-printer-state-message").filter(|m| !m.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_shown_without_its_secrets() {
        for (uri, shown) in [
            (
                "ipp://den.local:631/ipp/print",
                "ipp://den.local:631/ipp/print",
            ),
            (
                "smb://ann:s3cret@GROUP/host/laser",
                "smb://GROUP/host/laser",
            ),
            ("smb://ann:p@ss@host/laser", "smb://host/laser"),
            (
                "socket://10.0.0.9:9100?snmp=false",
                "socket://10.0.0.9:9100",
            ),
            ("usb://Acme/Laser?serial=A1", "usb://Acme/Laser"),
            ("cups-pdf:/", "cups-pdf:/"),
        ] {
            assert_eq!(super::without_secrets(uri), shown);
        }
    }

    #[test]
    fn a_printer_the_server_cannot_reach_does_not_say_printing() {
        let mut group = IppAttributeGroup::new(ipp::model::DelimiterTag::PrinterAttributes);
        let gone = "The printer is unreachable at this time.";
        for (name, value) in [
            (
                "printer-name",
                IppValue::NameWithoutLanguage("attic".try_into().unwrap()),
            ),
            ("printer-state", IppValue::Enum(4)),
            (
                "printer-state-message",
                IppValue::TextWithoutLanguage(gone.try_into().unwrap()),
            ),
        ] {
            let name = ipp::value::IppName::try_from(name).unwrap();
            let attribute = ipp::attribute::IppAttribute::new(name, value);
            group.attributes_mut().push(attribute);
        }
        let trouble = crate::words::printer_trouble(&printer(&group).unwrap());
        assert_eq!(trouble, Some(crate::words::Trouble::Offline));
    }

    #[test]
    fn a_queue_name_with_an_umlaut_is_read_back() {
        assert_eq!(queue_name("ipp://x/printers/B%C3%BCro"), "Büro");
    }
}
