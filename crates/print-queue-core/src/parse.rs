//! Printers and jobs from IPP attribute groups.

use ipp::attribute::IppAttributeGroup;
use ipp::value::IppValue;

use crate::kind::{Hints, Kind, classify};
use crate::model::{Job, JobState, Operations, Printer, PrinterState, Supply};

pub(crate) const PRINTER_ATTRIBUTES: &[&str] = &[
    "printer-name",
    "printer-info",
    "printer-state",
    "printer-state-reasons",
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

fn strings(group: &IppAttributeGroup, name: &str) -> Vec<String> {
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

fn kind(group: &IppAttributeGroup) -> Kind {
    classify(&Hints {
        printer_type: integer(group, "printer-type").map_or(0, |n| n as u32),
        model: &string(group, "printer-make-and-model").unwrap_or_default(),
        device_uri: &string(group, "device-uri").unwrap_or_default(),
        marker_types: &strings(group, "marker-types"),
        media: &strings(group, "media-supported"),
    })
}

pub(crate) fn printer(group: &IppAttributeGroup) -> Option<Printer> {
    let name = string(group, "printer-name")?;
    let title = string(group, "printer-info").filter(|i| !i.trim().is_empty());
    Some(Printer {
        title: title.unwrap_or_else(|| name.clone()),
        state: match integer(group, "printer-state") {
            Some(4) => PrinterState::Printing,
            Some(5) => PrinterState::Stopped,
            _ => PrinterState::Idle,
        },
        reasons: strings(group, "printer-state-reasons"),
        operations: Operations(
            values(group, "operations-supported")
                .iter()
                .filter_map(number)
                .filter_map(|n| u16::try_from(n).ok())
                .collect(),
        ),
        supplies: supplies(group),
        paper: string(group, "media-default"),
        kind: kind(group),
        name,
    })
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipp::attribute::IppAttribute;
    use ipp::model::DelimiterTag;

    fn group(attributes: Vec<(&str, IppValue)>) -> IppAttributeGroup {
        let mut g = IppAttributeGroup::new(DelimiterTag::PrinterAttributes);
        for (name, value) in attributes {
            g.attributes_mut().push(IppAttribute::new(
                ipp::value::IppName::try_from(name).unwrap(),
                value,
            ));
        }
        g
    }

    fn word(s: &str) -> IppValue {
        IppValue::Keyword(s.try_into().unwrap())
    }

    fn label(s: &str) -> IppValue {
        IppValue::NameWithoutLanguage(s.try_into().unwrap())
    }

    fn numbers(n: &[i32]) -> IppValue {
        IppValue::Array(n.iter().map(|&n| IppValue::Integer(n)).collect())
    }

    #[test]
    fn supplies_with_their_levels() {
        let g = group(vec![
            ("printer-name", label("attic")),
            (
                "marker-names",
                IppValue::Array(["Black", "Magenta", "Photo", "Waste"].map(label).to_vec()),
            ),
            (
                "marker-types",
                IppValue::Array(["toner", "toner", "ink", "waste-toner"].map(word).to_vec()),
            ),
            (
                "marker-colors",
                IppValue::Array(
                    ["#000000", "#FF00FF", "#00FFFF#FF00FF", "none"]
                        .map(label)
                        .to_vec(),
                ),
            ),
            ("marker-levels", numbers(&[62, 9, -1, 95])),
            ("marker-low-levels", numbers(&[5, 10, 10, 0])),
        ]);
        let supply = |name: &str, color: Option<&str>, level, low| Supply {
            name: name.into(),
            color: color.map(Into::into),
            level,
            low,
        };
        assert_eq!(
            printer(&g).unwrap().supplies,
            [
                supply("Black", Some("#000000"), Some(62), false),
                supply("Magenta", Some("#FF00FF"), Some(9), true),
                supply("Photo", None, None, false),
                supply("Waste", None, Some(95), true),
            ]
        );
    }

    #[test]
    fn a_printer_without_a_description_goes_by_its_queue_name() {
        let g = group(vec![
            ("printer-name", label("attic")),
            ("printer-info", label("")),
        ]);
        assert_eq!(printer(&g).unwrap().title, "attic");
    }

    #[test]
    fn a_job_with_hidden_name_and_owner() {
        let g = group(vec![
            ("job-id", IppValue::Integer(7)),
            ("job-state", IppValue::Enum(3)),
            (
                "job-printer-uri",
                IppValue::Uri("ipp://localhost/printers/front%2Droom".try_into().unwrap()),
            ),
            ("job-k-octets", IppValue::Integer(3)),
        ]);
        let job = job(&g, "me").unwrap();
        assert_eq!(
            (job.id, job.printer.as_str(), job.priority),
            (7, "front-room", 50)
        );
        assert_eq!((job.title, job.user, job.mine), (None, None, false));
        assert_eq!(job.size_bytes, Some(3072));
    }

    #[test]
    fn queue_names_survive_odd_escapes() {
        assert_eq!(queue_name("ipp://x/printers/a%2"), "a%2");
        assert_eq!(queue_name("ipp://x/printers/%zz"), "%zz");
        assert_eq!(queue_name("ipp://x/printers/B%C3%BCro"), "Büro");
    }

    #[test]
    fn the_sort_is_read_from_what_the_server_says() {
        let text = |s: &str| IppValue::TextWithoutLanguage(s.try_into().unwrap());
        let uri = |s: &str| IppValue::Uri(s.try_into().unwrap());
        let kind = |name: &str, value: IppValue| {
            printer(&group(vec![
                ("printer-name", label("attic")),
                (name, value),
            ]))
            .unwrap()
            .kind
        };
        assert_eq!(
            kind("printer-type", IppValue::Enum(0x400_0004)),
            Kind::AllInOne
        );
        assert_eq!(
            kind("printer-make-and-model", text("Acme Laser 400")),
            Kind::Laser
        );
        assert_eq!(kind("device-uri", uri("cups-pdf:/")), Kind::File);
        assert_eq!(kind("marker-types", word("ink-cartridge")), Kind::Inkjet);
        assert_eq!(
            kind("media-supported", word("iso_a1_594x841mm")),
            Kind::LargeFormat
        );
        assert_eq!(
            kind("media-default", word("iso_a1_594x841mm")),
            Kind::Unknown
        );
    }
}
