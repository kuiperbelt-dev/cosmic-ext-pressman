//! The little this crate needs to know about vCard text: a card's UID and the lines a change has to carry.

/// The value of the card's `UID` line, with folded continuation lines joined, text escapes undone and the ends
/// trimmed: the UID EDS reports for the card. The contact model reads it by the same rule (`tests/uid_rule.rs`).
pub fn card_uid(card: &str) -> Option<String> {
    let mut lines = card.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    while let Some(line) = lines.next() {
        let name_end = line.find([':', ';']).unwrap_or(line.len());
        // "item1.UID" is a grouped property; the group does not change what it is.
        let name = line[..name_end].rsplit('.').next().unwrap_or("");
        if !name.eq_ignore_ascii_case("UID") || name_end == line.len() {
            continue;
        }
        let value_start = line.find(':')? + 1;
        let mut value = line[value_start..].to_string();
        // Peek at continuation lines: they start with one space or tab.
        for next in lines.clone() {
            match next.strip_prefix([' ', '\t']) {
                Some(more) => value.push_str(more),
                None => break,
            }
        }
        let value = unescape(&value);
        let value = value.trim();
        return (!value.is_empty()).then(|| value.to_string());
    }
    None
}

#[cfg(feature = "write")]
/// `card` written to go over `stored`: with the stored card's revision and the lines EDS keeps about it (its ETag
/// among them), without which the change is refused.
pub fn with_bookkeeping(stored: &str, card: &str) -> String {
    let of_the_store = |line: &str| {
        let name = line.split([':', ';']).next().unwrap_or("");
        let name = name.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
        name == "REV" || name.starts_with("X-EVOLUTION-WEBDAV-")
    };
    let lines = |text: &str, wanted: bool| {
        let mut out = Vec::new();
        let mut taking = false;
        for line in text.split_inclusive('\n') {
            if !line.starts_with([' ', '\t']) {
                taking = of_the_store(line) == wanted;
            }
            if taking {
                out.push(format!("{}\r\n", line.trim_end_matches(['\r', '\n'])));
            }
        }
        out
    };
    let mut out = lines(card, false);
    let end = out
        .iter()
        .rposition(|l| l.trim_end().eq_ignore_ascii_case("END:VCARD"))
        .unwrap_or(out.len());
    out.splice(end..end, lines(stored, true));
    out.concat()
}

/// Undoes `\n`, `\N` and `\x` for any other `x`; a trailing backslash stays.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_a_folded_uid() {
        let c = "BEGIN:VCARD\r\nUID:abcdef\r\n ghijkl\r\n\tmn\r\nFN:X\r\nEND:VCARD\r\n";
        assert_eq!(card_uid(c).as_deref(), Some("abcdefghijklmn"));
    }

    #[test]
    fn a_change_carries_the_stored_cards_revision_and_bookkeeping() {
        let stored =
            "BEGIN:VCARD\r\nREV:2\r\nFN:Now\r\nX-EVOLUTION-WEBDAV-ETAG:ab\r\n cd\r\nEND:VCARD\r\n";
        let card = "BEGIN:VCARD\r\nFN:Then\r\nREV:1\r\nEND:VCARD\r\n";
        assert_eq!(
            with_bookkeeping(stored, card),
            "BEGIN:VCARD\r\nFN:Then\r\nREV:2\r\nX-EVOLUTION-WEBDAV-ETAG:ab\r\n cd\r\nEND:VCARD\r\n"
        );
    }
}
