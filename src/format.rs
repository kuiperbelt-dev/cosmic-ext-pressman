//! Numbers and times as the rows write them.

use chrono::{DateTime, Datelike, TimeZone};

use crate::fl;

/// "180 KB", "2.4 MB", "11 MB": three figures at most.
pub fn size(bytes: u64) -> String {
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.5 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit > 0 && value < 9.95 {
        format!("{value:.1} {}", units[unit])
    } else {
        format!("{} {}", value.round().max(1.0), units[unit])
    }
}

/// When a job ended, seen from `now`: the time, then "Yesterday", the weekday, or the date.
pub fn when<Tz: TimeZone>(then: &DateTime<Tz>, now: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let time = then.format("%-I:%M %p").to_string();
    let days = now.date_naive().num_days_from_ce() - then.date_naive().num_days_from_ce();
    match days {
        ..=0 => time,
        1 => fl!("when-yesterday", time = time),
        2..=6 => format!("{}, {time}", then.format("%A")),
        _ if then.year() == now.year() => format!("{}, {time}", then.format("%b %-d")),
        _ => format!("{}, {time}", then.format("%b %-d, %Y")),
    }
}

/// A paper's common name from its IPP media name, else its size.
pub fn paper(media: &str) -> String {
    let parts: Vec<&str> = media.split('_').collect();
    let known = |name: &str| match name {
        "letter" => Some(fl!("paper-letter")),
        "legal" => Some(fl!("paper-legal")),
        "executive" => Some(fl!("paper-executive")),
        "ledger" => Some(fl!("paper-tabloid")),
        "a3" => Some("A3".into()),
        "a4" => Some("A4".into()),
        "a5" => Some("A5".into()),
        "a6" => Some("A6".into()),
        "b5" => Some("B5".into()),
        _ => None,
    };
    let measured = |size: &str| match size.strip_suffix("in").and_then(|s| s.split_once('x')) {
        Some((width, height)) => fl!("paper-inches", width = width, height = height),
        None => size.to_owned(),
    };
    match parts.as_slice() {
        [_, name, size] => known(name).unwrap_or_else(|| measured(size)),
        _ => media.to_owned(),
    }
}
