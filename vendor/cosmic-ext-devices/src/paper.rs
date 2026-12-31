//! The paper people use where this computer is set to be.

/// US Letter, as an IPP media name.
pub const LETTER: &str = "na_letter_8.5x11in";
/// A4, as an IPP media name.
pub const A4: &str = "iso_a4_210x297mm";

/// The countries that print on Letter, by the Unicode CLDR.
const LETTER_COUNTRIES: &[&str] = &[
    "BZ", "CA", "CL", "CO", "CR", "GT", "MX", "NI", "PA", "PH", "PR", "SV", "US", "VE",
];

/// The paper for a locale such as `en_US.UTF-8`; `None` when it names no country.
fn of(locale: &str) -> Option<&'static str> {
    let language = locale.split(['.', '@']).next()?;
    let (_, country) = language.split_once('_')?;
    Some(if LETTER_COUNTRIES.contains(&country) {
        LETTER
    } else {
        A4
    })
}

/// The paper of this session's region, from `LC_ALL`, `LC_PAPER` or `LANG`.
pub fn paper() -> Option<&'static str> {
    ["LC_ALL", "LC_PAPER", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .and_then(|locale| of(&locale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_country_of_the_locale_decides_the_paper() {
        assert_eq!(of("en_US.UTF-8"), Some(LETTER));
        assert_eq!(of("fr_CA"), Some(LETTER));
        assert_eq!(of("en_GB.UTF-8"), Some(A4));
        assert_eq!(of("C"), None);
    }
}
