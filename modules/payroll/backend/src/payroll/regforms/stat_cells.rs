//! The cells of the statistics forms beside their figures: the heading and the explanations, named
//! as the templates of Держстат name them (`pdf_xsd_xls_2026_1.zip` of stat.gov.ua, the archive the
//! schemas are from), and the cells the program leaves empty, each group with its reason.

use module_sdk_ledger::xml::{FieldSpec, FormPackage};

/// The place of the heading, which has no line codes.
const HEAD: &str = "заголовок";
/// The place of the explanations under the figures.
const EXPLANATIONS: &str = "пояснення";

/// № 1-ПВ (місячна).
///
/// `KVED*` stands for the one tag `KVED` of the schema: the rule `coupling-enum-code` takes the exact
/// text for the value of an enum of `mod-vat`.
pub(super) fn s0301016(package: FormPackage) -> FormPackage {
    respondent(package)
        .field(FieldSpec::new("REP_PERNM", HEAD, "Звітний місяць"))
        .field(FieldSpec::new(
            "N1",
            EXPLANATIONS,
            "Середньооблікова кількість штатних працівників (ряд. 1040) ± 25 % і більше порівняно з попереднім періодом: основна причина відхилення",
        ))
        .field(FieldSpec::new(
            "N2",
            EXPLANATIONS,
            "Середня заробітна плата штатного працівника (ряд. 1070 / ряд. 1040 × 1000) ± 10 % і більше порівняно з попереднім періодом: основна причина відхилення",
        ))
        .leaves_empty("S0301016", &["NOMER", "N_1", "N_2", "KVED*"], NO_UNITS)
}

/// № 1-ПВ (квартальна).
pub(super) fn s0301121(package: FormPackage) -> FormPackage {
    respondent(package)
        .field(FieldSpec::new("REP_PERNM", HEAD, "Звітний квартал"))
        .leaves_empty("S0301121", &["NOMER", "N9", "N1", "N2"], NO_UNITS)
}

/// № 3-борг (місячна).
pub(super) fn s0220104(package: FormPackage) -> FormPackage {
    respondent(package)
        .field(FieldSpec::new(
            "MY_DATE",
            HEAD,
            "На 1 (назва місяця, наступного після звітного періоду)",
        ))
        .field(FieldSpec::new("YY", HEAD, "Рік дати, на яку складено звіт"))
        .field(FieldSpec::new(
            "N1",
            EXPLANATIONS,
            "Сума заборгованості з виплати заробітної плати (ряд. 2010) більше або менше 25 % порівняно з попереднім періодом: основна причина відхилення",
        ))
}

/// The part of the heading that the three templates share.
fn respondent(package: FormPackage) -> FormPackage {
    const FIELDS: &[(&str, &str)] = &[(
        "ZERO_ZVIT",
        "Інформація щодо відсутності даних: позначка – V",
    )];
    let code = package.code.clone();
    package
        .fields_from(
            &code,
            FIELDS
                .iter()
                .map(|(tag, label)| FieldSpec::new(tag, HEAD, label)),
        )
        .leaves_empty(&code, &["REASON", "REASON_KOD"], REASON)
}

const REASON: &str = "причину відсутності даних респондент обирає у програмі подання: у програмі обліку її не вказують, а довідника кодів Держстат не публікує";
const NO_UNITS: &str = "звіт складається за юридичну особу в цілому: показників за структурними підрозділами окремо програма не веде";
