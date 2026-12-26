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
        "letter" => Some("Letter"),
        "legal" => Some("Legal"),
        "executive" => Some("Executive"),
        "ledger" => Some("Tabloid"),
        "a3" => Some("A3"),
        "a4" => Some("A4"),
        "a5" => Some("A5"),
        "a6" => Some("A6"),
        "b5" => Some("B5"),
        _ => None,
    };
    match parts.as_slice() {
        [_, name, size] => known(name).map_or_else(|| size.to_string(), str::to_owned),
        _ => media.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn sizes() {
        assert_eq!(size(0), "1 KB");
        assert_eq!(size(180_000), "180 KB");
        assert_eq!(size(999_600), "1.0 MB");
        assert_eq!(size(2_400_000), "2.4 MB");
        assert_eq!(size(11_200_000), "11 MB");
        assert_eq!(size(6_100_000_000), "6.1 GB");
    }

    #[test]
    fn papers() {
        assert_eq!(paper("na_letter_8.5x11in"), "Letter");
        assert_eq!(paper("iso_a4_210x297mm"), "A4");
        assert_eq!(paper("na_ledger_11x17in"), "Tabloid");
        assert_eq!(paper("oe_photo-l_3.5x5in"), "3.5x5in");
        assert_eq!(paper("custom"), "custom");
    }

    #[test]
    fn times_by_how_long_ago() {
        let at = |month, day, hour, minute| {
            Utc.with_ymd_and_hms(2027, month, day, hour, minute, 0)
                .unwrap()
        };
        // Wednesday, March 10, 2027.
        let now = at(3, 10, 14, 22);
        assert_eq!(when(&at(3, 10, 14, 10), &now), "2:10 PM");
        assert_eq!(when(&at(3, 9, 16, 31), &now), "Yesterday, 4:31 PM");
        assert_eq!(when(&at(3, 8, 9, 15), &now), "Monday, 9:15 AM");
        assert_eq!(when(&at(3, 4, 9, 15), &now), "Thursday, 9:15 AM");
        assert_eq!(when(&at(3, 3, 9, 15), &now), "Mar 3, 9:15 AM");
        let old = Utc.with_ymd_and_hms(2026, 12, 2, 0, 5, 0).unwrap();
        assert_eq!(when(&old, &now), "Dec 2, 2026, 12:05 AM");
    }
}
