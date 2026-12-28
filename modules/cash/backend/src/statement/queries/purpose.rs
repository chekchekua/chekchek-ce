//! What the free text of a payment purpose says: the numbers of the invoices it names, the rate of
//! VAT, the format of a budget payment.

use std::sync::LazyLock;

use regex::Regex;

pub(super) fn lower(s: &str) -> String {
    s.to_lowercase()
}

pub(super) fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

#[expect(
    clippy::expect_used,
    reason = "a constant pattern: a mistake in it fails every test of this module"
)]
static MENTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    // The number of a document: up to four letters of the prefix and the digits.
    const NUMBER: &str = r"[a-zа-яіїєґ]{0,4}-?\d{1,20}";
    // A word of an invoice («рахунок-договір» is an invoice too), with or without the number right
    // after it.
    let invoice = format!(
        r"\b(?P<invoice>рахун\p{{L}}*(?:\s?-\s?(?:догов|факт)\p{{L}}*)?|рах(?:-ф\p{{L}}*)?\b\.?|сч(?:[её]т\p{{L}}*|\.)|інвойс\p{{L}}*|invoice)(?:\s*(?:№|#|n\b|no\b\.?)?\s*(?P<direct>{NUMBER}))?"
    );
    // A word of another document the next number is of.
    let other = r"\b(?P<other>дог(?:ов\p{L}*|-р\p{L}*)?\b\.?|д[-/]р\p{L}*|контракт\p{L}*|contract|угод\p{L}*|agreement|накладн\p{L}*|видатков\p{L}*|[трвпі]н\b|ттн\b|акт(?:у|ом|а|и|ів|ах|ами)?\b|специфікац\p{L}*|спецификац\p{L}*|замовл\p{L}*|заказ\p{L}*|заявк\p{L}*|order|додат(?:ок|к)\p{L}*|приложен\p{L}*|доручен\p{L}*|інструкц\p{L}*|квитанц\p{L}*|чек\p{L}*|поліс\p{L}*|довірен\p{L}*|рішенн\p{L}*|наказ\p{L}*|справ\p{L}*|тендер\p{L}*|лот\p{L}*)";
    let bare = format!(r"(?:№|#)\s*(?P<bare>{NUMBER})");
    Regex::new(&format!("(?i){invoice}|{other}|{bare}")).expect("valid regex")
});

/// A purpose of a budget payment under наказ Мінфіну № 148 (розд. II п. 2): the code of the kind of
/// payment (three digits, додаток 1) and the additional information, «101;…».
#[expect(
    clippy::expect_used,
    reason = "a constant pattern: a mistake in it fails every test of this module"
)]
static PAYMENT_KIND_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\d{3}\s*;").expect("valid regex"));

/// The format of a budget payment purpose, if it has one.
pub(super) fn budget_purpose_format(purpose: &str) -> Option<&'static str> {
    if purpose.trim_start().starts_with("*;") {
        // The format of наказ Мінфіну № 666, which lost force on 01.07.2023, is still written by
        // payers and banks.
        Some("призначення у форматі «*;код;…»")
    } else if PAYMENT_KIND_RE.is_match(purpose) {
        Some("призначення з кодом виду сплати «101;…»")
    } else {
        None
    }
}

#[expect(
    clippy::expect_used,
    reason = "a constant pattern: a mistake in it fails every test of this module"
)]
static VAT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)пдв\s*[(\-—]?\s*(20|14|7|0)\s*%").expect("valid regex"));

/// Normalized document number: `(letters, digits without leading zeros)`.
pub(super) fn number_key(s: &str) -> Option<(String, String)> {
    let letters: String = s
        .chars()
        .take_while(|c| !c.is_ascii_digit())
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
        .to_uppercase();
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits.trim_start_matches('0').to_string();
    if digits.is_empty() {
        None
    } else {
        Some((letters, digits))
    }
}

/// A number in the text of a purpose that may be the number of an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InvoiceMention {
    pub(super) letters: String,
    pub(super) digits: String,
    /// The text calls it an invoice («рахунок № 45»); `false`: a number without a word of any
    /// document («Оплата № 45»).
    pub(super) named: bool,
}

/// The numbers of invoices a purpose names. The number belongs to the nearest word of a document
/// before it: the number of a contract, an act, a waybill («договір № 7») is not a number of an
/// invoice.
pub(super) fn invoice_mentions(purpose: &str) -> Vec<InvoiceMention> {
    /// The document the text spoke of last.
    #[derive(Clone, Copy, PartialEq)]
    enum Of {
        Nothing,
        Invoice,
        Other,
    }
    let mut of = Of::Nothing;
    let mut out = Vec::new();
    for c in MENTION_RE.captures_iter(purpose) {
        if c.name("invoice").is_some() {
            of = Of::Invoice;
        } else if c.name("other").is_some() {
            of = Of::Other;
        }
        if of == Of::Other {
            continue;
        }
        if let Some((letters, digits)) = c
            .name("direct")
            .or_else(|| c.name("bare"))
            .and_then(|m| number_key(m.as_str()))
        {
            out.push(InvoiceMention {
                letters,
                digits,
                named: of == Of::Invoice,
            });
        }
    }
    out
}

/// VAT rate code mentioned in a purpose: `exempt` for «без ПДВ», the rate for «ПДВ 20%».
pub(super) fn purpose_vat_rate(purpose: &str) -> Option<&'static str> {
    let l = lower(purpose);
    if has_any(
        &l,
        &[
            "без пдв",
            "без податку на додану вартість",
            "пдв не обкладається",
        ],
    ) {
        return Some("EXEMPT");
    }
    VAT_RE
        .captures(&l)
        .and_then(|c| match c.get(1).map(|m| m.as_str()) {
            Some("20") => Some("20"),
            Some("14") => Some("14"),
            Some("7") => Some("7"),
            Some("0") => Some("0"),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mentions of a text as «letters digits», a number without the word of an invoice in
    /// brackets.
    fn mentions(text: &str) -> Vec<String> {
        invoice_mentions(text)
            .into_iter()
            .map(|m| {
                let n = format!("{}{}", m.letters, m.digits);
                if m.named { n } else { format!("({n})") }
            })
            .collect()
    }

    #[test]
    fn extracts_invoice_numbers() {
        for (text, expected) in [
            (
                "Оплата за товар згідно рах. №РП-000012 від 01.03.2026",
                vec!["РП12"],
            ),
            ("Оплата згідно рахунку 45, у т.ч. ПДВ", vec!["45"]),
            ("сплата по счету № 0077", vec!["77"]),
            ("Рахунок від 01.02.2026 № 7", vec!["7"]),
            ("Оплата рахунків № 5, № 6", vec!["5", "6"]),
            ("Рахунок-договір № 8 від 01.02.2026", vec!["8"]),
            ("Рахунок-фактура 9", vec!["9"]),
            ("Invoice No. 15", vec!["15"]),
            ("Оплата № 45 від 01.03.2026", vec!["(45)"]),
            ("Оплата за послуги", vec![]),
        ] {
            assert_eq!(mentions(text), expected, "{text}");
        }
    }

    /// A number belongs to the nearest word of a document before it.
    #[test]
    fn the_number_of_another_document_is_no_invoice() {
        for text in [
            "Аванс за товар, договір № 7",
            "Оплата зг. дог. № 7 від 01.02.2026",
            "Оплата за договором поставки товару від 01.02.2026 № 7",
            "Оплата, д-р № 7",
            "Оплата за контрактом №7",
            "Оплата за накладною № 7",
            "Оплата, акт № 7 від 28.02.2026",
            "Оплата за замовленням № 7",
            "Доплата, додаток № 7 до договору № 12",
        ] {
            assert!(mentions(text).is_empty(), "{text}: {:?}", mentions(text));
        }
        for (text, expected) in [
            ("Оплата рахунку № 12 за договором № 7", vec!["12"]),
            ("Договір № 7, рахунок № 12", vec!["12"]),
            ("Договір № 7, рах. 12", vec!["12"]),
        ] {
            assert_eq!(mentions(text), expected, "{text}");
        }
    }

    #[test]
    fn number_keys() {
        assert_eq!(number_key("РП-000012"), Some(("РП".into(), "12".into())));
        assert_eq!(number_key("12"), Some((String::new(), "12".into())));
        assert_eq!(number_key("РП-"), None);
    }

    #[test]
    fn vat_rate_from_purpose() {
        assert_eq!(
            purpose_vat_rate("Оплата, у т.ч. ПДВ 20% - 200.00"),
            Some("20")
        );
        assert_eq!(purpose_vat_rate("Оплата, ПДВ(7%)"), Some("7"));
        assert_eq!(purpose_vat_rate("Оплата послуг, без ПДВ"), Some("EXEMPT"));
        assert_eq!(purpose_vat_rate("Оплата"), None);
    }

    #[test]
    fn budget_purpose_formats() {
        // наказ Мінфіну № 148: the code of the kind of payment and free text
        assert!(budget_purpose_format("101;ПДФО за грудень 2025 р.").is_some());
        assert!(budget_purpose_format(" 140 ; податковий борг з податку на прибуток").is_some());
        // The former format of наказ № 666.
        assert!(
            budget_purpose_format("*;101;34554325;ПДФО за грудень 2025 р.;;11010100;").is_some()
        );
        // an ordinary purpose
        assert!(budget_purpose_format("Оплата за товари згідно з рахунком № 101").is_none());
        assert!(budget_purpose_format("1015;оплата").is_none());
    }
}
