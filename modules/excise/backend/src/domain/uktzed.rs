//! The codes of УКТ ЗЕД a kind of product is for: whether a code fits a kind, and the kind a code
//! names by itself.

/// The digits of a code («2208 60 11 00» → «2208601100»).
pub fn digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

/// The codes of a kind, as its card states them: «2208 20 12, 2208 20 62».
pub fn prefixes(codes: &str) -> Vec<String> {
    codes
        .split(',')
        .map(digits)
        .filter(|code| !code.is_empty())
        .collect()
}

/// The length of the longest code of `codes` that starts `uktzed`; `None` if none does. A code of
/// goods shorter than the code of the kind does not name the kind.
pub fn fit(codes: &str, uktzed: &str) -> Option<usize> {
    let goods = digits(uktzed);
    prefixes(codes)
        .into_iter()
        .filter(|prefix| goods.starts_with(prefix.as_str()))
        .map(|prefix| prefix.len())
        .max()
}

/// A subheading: a code of this length and longer names the kind, a heading of four digits only
/// allows it.
const SUBHEADING: usize = 6;

/// The kind that `uktzed` names by itself: one whose code is a subheading, when every other kind
/// that fits is known only by its heading.
pub fn only<'k, K>(kinds: &'k [(K, String)], uktzed: &str) -> Option<&'k K> {
    let mut named = kinds
        .iter()
        .filter(|(_, codes)| fit(codes, uktzed).is_some_and(|length| length >= SUBHEADING));
    let first = named.next()?;
    named.next().is_none().then_some(&first.0)
}

/// The headings whose goods the report always takes: alcohol, beer and wine, tobacco goods and
/// liquids for electronic cigarettes.
const HEADINGS: [&str; 8] = [
    "2203", "2204", "2205", "2206", "2208", "2402", "2403", "2404",
];

/// Whether goods with this code belong to the report even if the card names no kind.
pub fn is_reported(uktzed: &str) -> bool {
    let code = digits(uktzed);
    HEADINGS.iter().any(|heading| code.starts_with(heading))
}

/// The headings that also cover goods of the report among many others: alcoholic extracts and
/// drinks (2103, 2106) and raw tobacco (2401).
const PARTLY: [&str; 3] = ["2103", "2106", "2401"];

/// Whether the card of goods with this code shows the fields of the report.
pub fn may_be_reported(uktzed: &str) -> bool {
    let code = digits(uktzed);
    is_reported(uktzed) || PARTLY.iter().any(|heading| code.starts_with(heading))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds() -> Vec<(u32, String)> {
        [
            (59, "2208 60"),
            (60, "2208"),
            (62, "2208 30"),
            (66, "2208 20"),
            (68, "2208 20 12, 2208 20 62"),
            (69, "2208 20"),
            (47, "2203 00"),
            (76, "2402 20 90 20"),
        ]
        .map(|(code, codes)| (code, codes.to_string()))
        .into()
    }

    #[test]
    fn a_code_that_names_its_kind() {
        assert_eq!(only(&kinds(), "2208 60 11 00"), Some(&59));
        assert_eq!(only(&kinds(), "2203000100"), Some(&47));
        assert_eq!(only(&kinds(), "2402209020"), Some(&76));
    }

    #[test]
    fn a_code_of_several_kinds_names_none() {
        assert_eq!(only(&kinds(), "2208 20 12 00"), None);
        assert_eq!(only(&kinds(), "2208"), None);
        assert_eq!(only(&kinds(), "0902"), None);
    }

    #[test]
    fn a_kind_fits_by_the_start_of_the_code() {
        assert_eq!(fit("2208 20 12, 2208 20 62", "2208201200"), Some(8));
        assert_eq!(fit("2208 60", "2208 30 11 00"), None);
        assert!(is_reported("2208601100") && !is_reported("2106909800"));
    }
}
